//! Sequence diagrams: participants, lifelines, activations, messages, notes and frames.
use super::super::build::{self, Bound, Canvas};
use super::super::colour::{self, Swatch};
use super::super::graph::{MAX_DEPTH, Role};
use super::super::text::{self, plain, unquote};
use super::{Kind, Quiet, Source};
use crate::scene::{Anchor, Arrowhead, Bindings, Dash, Hand};
use std::collections::HashMap;

/// The most participants one sequence may declare (matches the native `uml_sequence` limit).
pub const MAX_PEOPLE: usize = 100;
/// The most steps one sequence may contain (messages, notes, fragments and activations).
pub const MAX_EVENTS: usize = 2_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    /// The source identifier of the participant, for marks.
    pub id: String,
    pub label: String,
    pub actor: bool,
    pub group: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub from: usize,
    pub to: usize,
    pub text: String,
    pub dashed: bool,
    pub head: Arrowhead,
    pub both: bool,
    pub activate: bool,
    pub deactivate: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Message(Message),
    /// Over a span of participants, or beside one.
    Note {
        first: usize,
        last: usize,
        side: i8,
        text: String,
    },
    Activate(usize),
    Deactivate(usize),
    Create(usize),
    Destroy(usize),
    Open {
        kind: String,
        text: String,
        fill: Option<String>,
    },
    Else(String),
    End,
}

#[derive(Debug, Default)]
pub struct Sequence {
    pub title: Option<String>,
    pub people: Vec<Person>,
    /// Title and colour of participant groups.
    pub groups: Vec<(String, Option<String>)>,
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
}

const ARROWS: &[(&str, bool, Arrowhead, bool)] = &[
    ("<<-->>", true, Arrowhead::Arrow, true),
    ("<<->>", false, Arrowhead::Arrow, true),
    ("-->>", true, Arrowhead::Arrow, false),
    ("->>", false, Arrowhead::Arrow, false),
    ("--x", true, Arrowhead::Bar, false),
    ("-x", false, Arrowhead::Bar, false),
    ("--)", true, Arrowhead::Arrow, false),
    ("-)", false, Arrowhead::Arrow, false),
    ("-->", true, Arrowhead::None, false),
    ("->", false, Arrowhead::None, false),
];

struct Parser {
    s: Sequence,
    ids: HashMap<String, usize>,
    depth: usize,
    group: Option<usize>,
    number: Option<(u32, u32)>,
    skipped: usize,
    full: bool,
}

struct Parsed {
    s: Sequence,
    /// Raw source line ranges of the parsed messages, in order.
    message_ranges: Vec<(usize, usize)>,
}

pub fn parse(source: &Source) -> Sequence {
    parse_full(source, None).s
}

fn parse_full(source: &Source, ranges: Option<Vec<(usize, usize)>>) -> Parsed {
    let mut p = Parser {
        s: Sequence {
            title: source.title.clone(),
            ..Sequence::default()
        },
        ids: HashMap::new(),
        depth: 0,
        group: None,
        number: None,
        skipped: 0,
        full: false,
    };
    let mut quiet = Quiet::new();
    let mut message_ranges = Vec::new();
    for (index, line) in std::iter::once(&source.header)
        .chain(&source.body)
        .enumerate()
    {
        let line = line.trim().trim_end_matches(';').trim();
        if line.is_empty() || quiet.skips(line) {
            continue;
        }
        let before = p.s.events.len();
        if p.line(line).is_none() {
            p.skipped += 1;
        } else if p.s.events.len() > before
            && matches!(p.s.events.last(), Some(Event::Message(_)))
            && let Some(range) = ranges.as_ref().and_then(|r| r.get(index))
        {
            message_ranges.push(*range);
        }
    }
    for _ in 0..p.depth {
        p.s.events.push(Event::End);
    }
    if p.full {
        p.s.warnings
            .push(format!("Only the first {MAX_EVENTS} steps were drawn"));
    }
    if p.skipped > 0 {
        let s = if p.skipped == 1 { "" } else { "s" };
        p.s.warnings
            .push(format!("{} line{s} could not be read", p.skipped));
    }
    Parsed {
        s: p.s,
        message_ranges,
    }
}

fn clean_open(line: &str) -> bool {
    line.matches('"').count() % 2 == 1 && ["[\"", "(\"", "{\""].iter().any(|t| line.contains(t))
}

/// Like `mermaid::open`, keeping the 0-based raw line range of each logical line so editors can
/// map a parsed message back to the line of the saved source. The ranges parallel
/// `once(header).chain(body)` (the header shares its raw line with the first content line).
fn open_with_ranges(text: &str) -> Option<(Source, Vec<(usize, usize)>)> {
    let raw: Vec<&str> = text
        .trim_start_matches('\u{feff}')
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut i = 0usize;
    while i < raw.len() && raw[i].trim().is_empty() {
        i += 1;
    }
    let mut title = None;
    if i < raw.len() && raw[i].trim() == "---" {
        i += 1;
        while i < raw.len() {
            let line = raw[i].trim();
            if line == "---" {
                i += 1;
                break;
            }
            if let Some(t) = line.strip_prefix("title:") {
                title = Some(super::super::text::plain(super::super::text::unquote(t)))
                    .filter(|t| !t.is_empty());
            }
            i += 1;
        }
    }
    let mut clean: Vec<(String, usize, usize)> = Vec::new();
    let mut directive = false;
    let limit = raw.len().min(20_000);
    while i < limit {
        let line = raw[i].trim();
        if directive || line.starts_with("%%{") {
            directive = !line.contains("}%%");
            i += 1;
            continue;
        }
        if line.is_empty() || line.starts_with("%%") {
            i += 1;
            continue;
        }
        let line = match line.find(" %%") {
            Some(at) if line[..at].matches('"').count().is_multiple_of(2) => line[..at].trim_end(),
            _ => line,
        };
        if let Some(last) = clean.last_mut()
            && clean_open(&last.0)
            && last.0.len() < 4_000
        {
            last.0.push_str("<br/>");
            last.0.push_str(line);
            last.2 = i + 1;
            i += 1;
            continue;
        }
        clean.push((line.to_owned(), i, i + 1));
        i += 1;
    }
    let mut iter = clean.into_iter();
    let (first, first_start, first_end) = iter.next()?;
    let first = first.trim_end_matches(';').trim().to_owned();
    let (word, header) = match first.find(|c: char| c.is_whitespace() || c == ';') {
        Some(at) => (&first[..at], first[at + 1..].trim()),
        None => (first.as_str(), ""),
    };
    let kind = super::kind_of(word.trim_end_matches(':'))?;
    let mut body = Vec::new();
    let mut ranges = vec![(first_start, first_end)];
    for (line, start, end) in iter {
        body.push(line);
        ranges.push((start, end));
    }
    Some((
        Source {
            kind,
            title,
            header: header.to_owned(),
            body,
        },
        ranges,
    ))
}

/// 0-based raw line ranges (`start`, exclusive `end`) of the message lines in a Mermaid sequence
/// source, in parsed order. Used by the native `uml_sequence` editor to reorder a message or
/// edit one message label without touching the rest of the source.
pub fn source_message_ranges(text: &str) -> Vec<(usize, usize)> {
    let Some((source, ranges)) = open_with_ranges(text) else {
        return Vec::new();
    };
    if source.kind != Kind::Sequence {
        return Vec::new();
    }
    parse_full(&source, Some(ranges)).message_ranges
}

impl Parser {
    fn event(&mut self, e: Event) {
        if self.s.events.len() >= MAX_EVENTS {
            self.full = true;
        } else {
            match &e {
                Event::Open { .. } => self.depth += 1,
                Event::End => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
            self.s.events.push(e);
        }
    }

    fn line(&mut self, line: &str) -> Option<()> {
        let (word, rest) = line
            .split_once(char::is_whitespace)
            .map_or((line, ""), |(w, r)| (w, r.trim()));
        match word.trim_end_matches(':') {
            "participant" | "actor" => {
                self.declare(rest, word == "actor")?;
            }
            "create" => {
                let (kind, name) = rest.split_once(char::is_whitespace)?;
                let v = self.declare(name.trim(), kind == "actor")?;
                self.event(Event::Create(v));
            }
            "destroy" => {
                let v = self.person(rest)?;
                self.event(Event::Destroy(v));
            }
            "title" => {
                self.s.title = Some(plain(unquote(
                    line["title".len()..].trim_start_matches(':'),
                )));
            }
            "autonumber" => {
                let mut numbers = rest.split_whitespace().filter_map(|n| n.parse().ok());
                self.number = (rest != "off")
                    .then(|| (numbers.next().unwrap_or(1), numbers.next().unwrap_or(1)));
            }
            "activate" => {
                let v = self.person(rest)?;
                self.event(Event::Activate(v));
            }
            "deactivate" => {
                let v = self.person(rest)?;
                self.event(Event::Deactivate(v));
            }
            "note" | "Note" => self.note(rest)?,
            "loop" | "alt" | "opt" | "par" | "critical" | "break" | "par_over" => {
                if self.depth >= MAX_DEPTH {
                    return None;
                }
                let kind = if word == "par_over" { "par" } else { word };
                self.event(Event::Open {
                    kind: kind.into(),
                    text: plain(rest),
                    fill: None,
                });
            }
            "rect" => {
                if self.depth >= MAX_DEPTH {
                    return None;
                }
                let fill = colour::css(rest).unwrap_or_else(|| colour::CLUSTER.fill.into());
                self.event(Event::Open {
                    kind: String::new(),
                    text: String::new(),
                    fill: Some(fill),
                });
            }
            "else" | "and" | "option" => self.event(Event::Else(plain(rest))),
            "box" => {
                let mut parts = rest.splitn(2, char::is_whitespace);
                let first = parts.next().unwrap_or("");
                let (color, title) = match (rest.find('('), rest.find(')')) {
                    (Some(a), Some(b)) if a < b && rest.starts_with("rgb") => {
                        (colour::css(&rest[..=b]), rest[b + 1..].trim())
                    }
                    _ => match colour::css(first) {
                        Some(c) => (Some(c), parts.next().unwrap_or("").trim()),
                        None => (None, rest),
                    },
                };
                self.s.groups.push((plain(title), color));
                self.group = Some(self.s.groups.len() - 1);
            }
            "end" => {
                if self.group.is_some() && self.depth == 0 {
                    self.group = None;
                } else if self.depth > 0 {
                    self.event(Event::End);
                }
            }
            _ => self.message(line)?,
        }
        Some(())
    }

    fn declare(&mut self, rest: &str, actor: bool) -> Option<usize> {
        let (rest, config) = match rest.find("@{") {
            Some(at) => (rest[..at].trim(), &rest[at..]),
            None => (rest, ""),
        };
        let (id, label) = match rest.split_once(" as ") {
            Some((id, label)) => (id.trim(), plain(unquote(label))),
            None => (rest, plain(unquote(rest))),
        };
        let actor = actor || config.contains("actor");
        let v = self.person(id)?;
        let group = self.group;
        let person = &mut self.s.people[v];
        person.label = label;
        person.actor = actor;
        person.group = group.or(person.group);
        Some(v)
    }

    fn person(&mut self, id: &str) -> Option<usize> {
        let id = unquote(id);
        if id.is_empty() || id.len() > 200 {
            return None;
        }
        if let Some(&v) = self.ids.get(id) {
            return Some(v);
        }
        if self.s.people.len() >= MAX_PEOPLE {
            let text = format!("Only the first {MAX_PEOPLE} participants were drawn");
            if !self.s.warnings.contains(&text) {
                self.s.warnings.push(text);
            }
            return None;
        }
        self.s.people.push(Person {
            id: id.to_owned(),
            label: plain(id),
            actor: false,
            group: self.group,
        });
        self.ids.insert(id.to_owned(), self.s.people.len() - 1);
        Some(self.s.people.len() - 1)
    }

    fn note(&mut self, rest: &str) -> Option<()> {
        let (place, text) = rest.split_once(':')?;
        let lower = place.to_ascii_lowercase();
        let (side, names) = if lower.starts_with("left of ") {
            (-1, &place[8..])
        } else if lower.starts_with("right of ") {
            (1, &place[9..])
        } else if lower.starts_with("over ") {
            (0, &place[5..])
        } else {
            return None;
        };
        let people: Vec<usize> = names
            .split(',')
            .map(str::trim)
            .map(|n| self.person(n))
            .collect::<Option<_>>()?;
        let (first, last) = (*people.iter().min()?, *people.iter().max()?);
        self.event(Event::Note {
            first,
            last,
            side,
            text: plain(text),
        });
        Some(())
    }

    fn message(&mut self, line: &str) -> Option<()> {
        let (head, text) = line.split_once(':').unwrap_or((line, ""));
        // The earliest arrow, and the longest that starts there.
        let (at, arrow) = (0..head.len())
            .filter(|i| head.is_char_boundary(*i))
            .find_map(|i| {
                ARROWS
                    .iter()
                    .find(|a| head[i..].starts_with(a.0))
                    .map(|a| (i, a))
            })?;
        let from = head[..at].trim();
        let mut to = head[at + arrow.0.len()..].trim();
        let (mut activate, mut deactivate) = (false, false);
        if let Some(t) = to.strip_prefix('+') {
            (to, activate) = (t.trim(), true);
        } else if let Some(t) = to.strip_prefix('-') {
            (to, deactivate) = (t.trim(), true);
        }
        let from = from.trim_end_matches("()").trim_end();
        let to = to.trim_start_matches("()").trim_start();
        if from.is_empty() || to.is_empty() || to.contains(['>', '<']) {
            return None;
        }
        let from = self.person(from)?;
        let to = self.person(to)?;
        let mut text = plain(text);
        if let Some((n, step)) = &mut self.number {
            text = if text.is_empty() {
                format!("{n}")
            } else {
                format!("{n}. {text}")
            };
            *n = n.saturating_add(*step);
        }
        let (_, dashed, head, both) = *arrow;
        self.event(Event::Message(Message {
            from,
            to,
            text,
            dashed,
            head,
            both,
            activate,
            deactivate,
        }));
        Some(())
    }
}

const HEAD_GAP: f32 = 34.0;
const BAR: f32 = 12.0;

struct Bar {
    person: usize,
    depth: usize,
    top: f32,
    bottom: Option<f32>,
    id: String,
}

struct Frame {
    kind: String,
    text: String,
    fill: Option<String>,
    top: f32,
    bottom: f32,
    depth: usize,
    first: usize,
    last: usize,
    /// Room beyond the outermost lifelines for what is drawn there.
    reach: [f32; 2],
    parts: Vec<(f32, String)>,
}

struct Wire {
    message: Message,
    y: f32,
    bars: [Option<usize>; 2],
    /// Ends at the box of the participant it creates.
    creates: bool,
}

pub fn draw(s: &Sequence, hand: Hand) -> Canvas {
    let mut canvas = Canvas::new(hand);
    canvas.warnings = s.warnings.clone();
    let scale = canvas.scale();
    let n = s.people.len();
    let label = |m: &Message| text::wrap(&m.text, text::SMALL * scale, 240.0).join("\n");
    let label_size = |t: &str| {
        if t.is_empty() {
            return [0.0, 0.0];
        }
        let [w, h] = text::block(t, text::SMALL * scale, f32::MAX);
        [w + 12.0, h]
    };
    let note_size = |t: &str, max: f32| {
        let [w, h] = text::block(t, 13.0 * scale, max);
        [w + 28.0, h + 20.0]
    };
    let heads: Vec<[f32; 2]> = s
        .people
        .iter()
        .map(|p| {
            let [w, h] = text::block(&p.label, text::BODY * scale, 170.0);
            [(w + 34.0).max(104.0), (h + 24.0).max(44.0)]
        })
        .collect();
    let head_h = heads.iter().map(|h| h[1]).fold(44.0, f32::max);

    // Columns: every label and note must fit between the lifelines it spans.
    let mut gaps: Vec<f32> = (1..n)
        .map(|i| (heads[i - 1][0] + heads[i][0]) / 2.0 + 44.0)
        .collect();
    let mut ends = [0.0f32; 2];
    let mut need = |a: usize, b: usize, room: f32| {
        let span = b - a;
        if span == 0 {
            return;
        }
        let have: f32 = gaps[a..b].iter().sum();
        if have < room {
            let each = (room - have) / span as f32;
            gaps[a..b].iter_mut().for_each(|g| *g += each);
        }
    };
    for e in &s.events {
        match e {
            Event::Message(m) if m.from != m.to => {
                let (a, b) = (m.from.min(m.to), m.from.max(m.to));
                need(a, b, label_size(&label(m))[0] + 46.0);
            }
            Event::Message(m) => {
                let room =
                    loop_reach(label_size(&label(m))[0]) + label_size(&label(m))[0] / 2.0 + 16.0;
                if m.from + 1 < n {
                    need(m.from, m.from + 1, room + 14.0);
                } else {
                    ends[1] = ends[1].max(room);
                }
            }
            Event::Note {
                first,
                last,
                side,
                text,
            } => {
                let w = note_size(text, 220.0)[0];
                match side {
                    -1 if *first > 0 => need(first - 1, *first, w + 34.0),
                    -1 => ends[0] = ends[0].max(w + 20.0),
                    1 if last + 1 < n => need(*last, last + 1, w + 34.0),
                    1 => ends[1] = ends[1].max(w + 20.0),
                    _ if first == last => {
                        let half = w / 2.0 + 16.0;
                        if *first > 0 {
                            need(first - 1, *first, half + 20.0);
                        } else {
                            ends[0] = ends[0].max(half);
                        }
                        if last + 1 < n {
                            need(*last, last + 1, half + 20.0);
                        } else {
                            ends[1] = ends[1].max(half);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let mut x = Vec::with_capacity(n);
    let mut at = heads.first().map_or(0.0, |h| h[0] / 2.0);
    for i in 0..n {
        if i > 0 {
            at += gaps[i - 1];
        }
        x.push(at);
    }

    // Walk down the events.
    let mut y = head_h + HEAD_GAP;
    let mut bars: Vec<Bar> = Vec::new();
    let mut open_bars: Vec<Vec<usize>> = vec![vec![]; n];
    let mut frames: Vec<Frame> = Vec::new();
    let mut open_frames: Vec<usize> = Vec::new();
    let mut wires: Vec<Wire> = Vec::new();
    let mut notes: Vec<([f32; 4], String)> = Vec::new();
    let mut born = vec![None; n];
    let mut died: Vec<Option<f32>> = vec![None; n];
    let mut creating: Vec<usize> = Vec::new();
    let mut dying: Vec<usize> = Vec::new();
    let touch = |frames: &mut Vec<Frame>, open: &[usize], a: usize, b: usize, reach: [f32; 2]| {
        for &f in open {
            let f = &mut frames[f];
            if a < f.first || f.first == usize::MAX {
                (f.first, f.reach[0]) = (a, reach[0]);
            } else if a == f.first {
                f.reach[0] = f.reach[0].max(reach[0]);
            }
            if b > f.last || f.last == usize::MAX {
                (f.last, f.reach[1]) = (b, reach[1]);
            } else if b == f.last {
                f.reach[1] = f.reach[1].max(reach[1]);
            }
        }
    };
    let begin = |bars: &mut Vec<Bar>, open: &mut Vec<Vec<usize>>, v: usize, top: f32| {
        open[v].push(bars.len());
        bars.push(Bar {
            person: v,
            depth: open[v].len() - 1,
            top,
            bottom: None,
            id: build::fresh(),
        });
    };
    for e in &s.events {
        match e {
            Event::Message(m) => {
                let size = label_size(&label(m));
                y += (size[1] / 2.0 - 8.0).max(0.0);
                let creates = creating.contains(&m.to);
                if creates {
                    creating.retain(|v| *v != m.to);
                    y += (heads[m.to][1] / 2.0 - 14.0).max(0.0);
                    born[m.to] = Some(y + heads[m.to][1] / 2.0);
                }
                let mut wire = Wire {
                    message: m.clone(),
                    y,
                    bars: [None, None],
                    creates,
                };
                wire.bars[0] = open_bars[m.from].last().copied();
                if m.activate {
                    begin(&mut bars, &mut open_bars, m.to, y);
                }
                wire.bars[1] = open_bars[m.to].last().copied();
                if m.from == m.to {
                    wire.bars[0] = wire.bars[0].or(wire.bars[1]);
                }
                let reach = if m.from == m.to {
                    let w = label_size(&label(m))[0];
                    [24.0, loop_reach(w) + w / 2.0 + 10.0]
                } else {
                    [24.0, 24.0]
                };
                touch(
                    &mut frames,
                    &open_frames,
                    m.from.min(m.to),
                    m.from.max(m.to),
                    reach,
                );
                wires.push(wire);
                if m.from == m.to {
                    y += 28.0;
                }
                if m.deactivate
                    && let Some(b) = open_bars[m.from].pop()
                {
                    bars[b].bottom = Some(y);
                }
                for v in [m.from, m.to] {
                    if dying.contains(&v) {
                        dying.retain(|d| *d != v);
                        died[v] = Some(y);
                        for b in open_bars[v].drain(..) {
                            bars[b].bottom = Some(y);
                        }
                    }
                }
                y += 40.0
                    + (size[1] / 2.0 - 8.0).max(0.0)
                    + if creates {
                        heads[m.to][1] / 2.0 - 8.0
                    } else {
                        0.0
                    };
            }
            Event::Note {
                first,
                last,
                side,
                text,
            } => {
                let span = x[*last] - x[*first];
                let [w, h] = note_size(
                    text,
                    if *side == 0 {
                        (span + 40.0).max(220.0)
                    } else {
                        220.0
                    },
                );
                let left = match side {
                    -1 => x[*first] - w - 16.0,
                    1 => x[*last] + 16.0,
                    _ => {
                        let w = w.max(if first == last { 0.0 } else { span + 56.0 });
                        (x[*first] + x[*last] - w) / 2.0
                    }
                };
                let w = if *side == 0 && first != last {
                    w.max(span + 56.0)
                } else {
                    w
                };
                y -= 14.0;
                notes.push(([left, y, w, h], text.clone()));
                let reach = [x[*first] - left + 8.0, left + w - x[*last] + 8.0];
                touch(
                    &mut frames,
                    &open_frames,
                    *first,
                    *last,
                    [reach[0].max(24.0), reach[1].max(24.0)],
                );
                y += h + 30.0;
            }
            Event::Activate(v) => {
                let top = wires.last().map_or(y - 20.0, |w| w.y);
                begin(&mut bars, &mut open_bars, *v, top);
                if let Some(w) = wires.last_mut()
                    && w.message.to == *v
                {
                    w.bars[1] = open_bars[*v].last().copied();
                }
            }
            Event::Deactivate(v) => {
                if let Some(b) = open_bars[*v].pop() {
                    bars[b].bottom = Some((y - 30.0).max(bars[b].top + 14.0));
                }
            }
            Event::Create(v) => creating.push(*v),
            Event::Destroy(v) => dying.push(*v),
            Event::Open { kind, text, fill } => {
                let depth = open_frames.len();
                open_frames.push(frames.len());
                frames.push(Frame {
                    kind: kind.clone(),
                    text: text.clone(),
                    fill: fill.clone(),
                    top: y - 18.0,
                    bottom: y,
                    depth,
                    first: usize::MAX,
                    last: usize::MAX,
                    reach: [24.0, 24.0],
                    parts: vec![],
                });
                y += if kind.is_empty() { 8.0 } else { 34.0 };
            }
            Event::Else(text) => {
                if let Some(&f) = open_frames.last() {
                    y -= 4.0;
                    frames[f].parts.push((y, text.clone()));
                    y += 38.0;
                }
            }
            Event::End => {
                if let Some(f) = open_frames.pop() {
                    frames[f].bottom = y - 8.0;
                    y += 22.0;
                }
            }
        }
    }
    let bottom = y - 4.0;
    for b in &mut bars {
        b.bottom.get_or_insert(bottom - 8.0);
        b.bottom = b.bottom.map(|v| v.max(b.top + 14.0));
    }

    // Background first.
    let mut groups: Vec<Option<(f32, f32)>> = vec![None; s.groups.len()];
    for (i, p) in s.people.iter().enumerate() {
        if let Some(g) = p.group {
            let (lo, hi) = (x[i] - heads[i][0] / 2.0, x[i] + heads[i][0] / 2.0);
            let span = groups[g].get_or_insert((lo, hi));
            *span = (span.0.min(lo), span.1.max(hi));
        }
    }
    for (g, (title, fill)) in groups.iter().zip(&s.groups) {
        let Some((lo, hi)) = g else { continue };
        let head = if title.is_empty() { 14.0 } else { 34.0 };
        let fill = fill.clone().unwrap_or_else(|| colour::CLUSTER.fill.into());
        let e = canvas.shape(
            "rect",
            [lo - 14.0, -head, hi - lo + 28.0, bottom + head + 12.0],
            colour::CLUSTER,
            "",
        );
        e.style.stroke_width = 1.0;
        e.style.fill = colour::fade(&fill, if fill.len() == 7 { 0.35 } else { 1.0 });
        let id = e.id.clone();
        if !title.is_empty() {
            let t = canvas.text([lo - 2.0, -head + 8.0], title, 13.0, "auto");
            t.parent = Some(id);
        }
    }
    let extent = |f: &Frame, frames: &[Frame]| {
        let (first, last) = if f.first == usize::MAX {
            (0, n - 1)
        } else {
            (f.first, f.last)
        };
        // A frame holds the frames inside it.
        let inner = frames
            .iter()
            .filter(|g| g.top > f.top && g.bottom < f.bottom)
            .map(|g| g.depth)
            .max();
        let pad = inner.map_or(0.0, |d| 12.0 * (d - f.depth) as f32);
        let mut lo = x[first] - f.reach[0].max(24.0) - pad - 12.0;
        let mut hi = x[last] + f.reach[1].max(24.0) + pad + 12.0;
        for g in frames
            .iter()
            .filter(|g| g.top > f.top && g.bottom < f.bottom && g.first != usize::MAX)
        {
            lo = lo.min(x[g.first] - g.reach[0] - 12.0 * (1 + g.depth - f.depth) as f32);
            hi = hi.max(x[g.last] + g.reach[1] + 12.0 * (1 + g.depth - f.depth) as f32);
        }
        let title = text::width(&f.kind, 12.0 * scale) + text::width(&f.text, 12.0 * scale) + 70.0;
        (lo, hi.max(lo + title.min(700.0)))
    };
    for f in frames.iter().filter(|f| f.kind.is_empty()) {
        let (lo, hi) = extent(f, &frames);
        let e = canvas.add("rect", [lo, f.top, hi - lo, f.bottom - f.top]);
        e.style.fill = f.fill.clone().map_or_else(String::new, |c| {
            colour::fade(&c, if c.len() == 7 { 0.45 } else { 1.0 })
        });
        e.style.stroke = "transparent".into();
        e.style.stroke_width = 0.0;
        e.style.corner_radius = 8.0;
    }
    for f in frames.iter().filter(|f| !f.kind.is_empty()) {
        let (lo, hi) = extent(f, &frames);
        let e = canvas.shape(
            "rect",
            [lo, f.top, hi - lo, f.bottom - f.top],
            colour::CLUSTER,
            "",
        );
        e.style.stroke_width = 1.25;
        e.style.corner_radius = 8.0;
        let id = e.id.clone();
        let w = text::width(&f.kind, 12.0 * scale) + 20.0;
        let tab = canvas.shape(
            "rect",
            [lo, f.top, w, 22.0],
            Swatch {
                stroke: colour::CLUSTER.stroke,
                fill: colour::GREY.fill,
            },
            &f.kind,
        );
        tab.style.stroke_width = 1.25;
        tab.style.corner_radius = 6.0;
        tab.style.font_size = Some(text::SMALL);
        tab.parent = Some(id.clone());
        if !f.text.is_empty() {
            let t = canvas.text(
                [lo + w + 10.0, f.top + 3.0],
                &format!("[{}]", f.text),
                text::SMALL,
                "auto",
            );
            t.parent = Some(id.clone());
        }
        for (y, t) in &f.parts {
            let line = canvas.path("line", &[[lo, *y - 10.0], [hi, *y - 10.0]], false);
            line.style.stroke = colour::CLUSTER.stroke.into();
            line.style.stroke_width = 1.25;
            line.style.dash = Dash::Dashed;
            line.parent = Some(id.clone());
            if !t.is_empty() {
                let t = canvas.text(
                    [lo + 14.0, *y - 6.0],
                    &format!("[{t}]"),
                    text::SMALL,
                    "auto",
                );
                t.parent = Some(id.clone());
            }
        }
    }

    // People, then their lifelines and activations.
    let mut lives: Vec<(String, [f32; 4])> = Vec::new();
    let mut boxes: Vec<(String, [f32; 4])> = Vec::new();
    for (i, p) in s.people.iter().enumerate() {
        let [w, h] = heads[i];
        let base = born[i].unwrap_or(head_h);
        let r = [x[i] - w / 2.0, base - h, w, h];
        let swatch = if p.actor {
            colour::GREEN
        } else {
            Role::guess(&p.label).unwrap_or_default().swatch()
        };
        let e = canvas.shape("rect", r, swatch, &p.label);
        e.style.corner_radius = if p.actor { h / 2.0 } else { 8.0 };
        let id = e.id.clone();
        let end = died[i].unwrap_or(bottom);
        let line = canvas.path("line", &[[x[i], base], [x[i], end.max(base + 1.0)]], false);
        line.style.stroke = colour::CLUSTER.stroke.into();
        line.style.stroke_width = 1.25;
        line.style.dash = Dash::Dashed;
        line.parent = Some(id.clone());
        lives.push((
            line.id.clone(),
            [x[i], base, 0.0, end.max(base + 1.0) - base],
        ));
        if died[i].is_some() {
            for flip in [-1.0, 1.0] {
                let cross = canvas.path(
                    "line",
                    &[
                        [x[i] - 7.0, end - 7.0 * flip],
                        [x[i] + 7.0, end + 7.0 * flip],
                    ],
                    false,
                );
                cross.style.stroke = colour::RED.stroke.into();
                cross.parent = Some(id.clone());
            }
        }
        boxes.push((id, r));
    }
    let bar_rect = |b: &Bar| {
        let left = x[b.person] - BAR / 2.0 + 5.0 * b.depth as f32;
        [left, b.top, BAR, b.bottom.unwrap_or(b.top + 14.0) - b.top]
    };
    for b in &bars {
        let e = canvas.shape("rect", bar_rect(b), colour::PURPLE, "");
        e.id.clone_from(&b.id);
        e.style.corner_radius = 2.0;
        e.style.stroke_width = 1.25;
        e.parent = Some(boxes[b.person].0.clone());
    }
    for (r, t) in &notes {
        let e = canvas.shape("sticky", *r, colour::STICKY, t);
        e.style.corner_radius = 4.0;
        e.style.stroke_width = 1.25;
        e.style.font_size = Some(13.0);
    }
    for w in &wires {
        let m = &w.message;
        // Where this end meets its lifeline: an open activation's side, or the line itself.
        let meet = |v: usize, bar: Option<usize>, right: bool, y: f32| {
            let bar = bar
                .map(|b| &bars[b])
                .filter(|b| y >= b.top - 0.5 && y <= b.bottom.unwrap_or(y) + 0.5);
            match bar {
                Some(b) => {
                    let r = bar_rect(b);
                    ([if right { r[0] + r[2] } else { r[0] }, y], b.id.clone(), r)
                }
                None => ([x[v], y], lives[v].0.clone(), lives[v].1),
            }
        };
        let text = label(m);
        let (points, a, b) = if m.from == m.to {
            let (a, b) = (
                meet(m.from, w.bars[0], true, w.y),
                meet(m.to, w.bars[1], true, w.y + 26.0),
            );
            let reach = x[m.from] + loop_reach(label_size(&text)[0]);
            (vec![a.0, [reach, w.y], [reach, w.y + 26.0], b.0], a, b)
        } else {
            let right = x[m.to] > x[m.from];
            let a = meet(m.from, w.bars[0], right, w.y);
            let b = if w.creates {
                let (id, r) = &boxes[m.to];
                (
                    [if right { r[0] } else { r[0] + r[2] }, w.y],
                    id.clone(),
                    *r,
                )
            } else {
                meet(m.to, w.bars[1], !right, w.y)
            };
            (vec![a.0, b.0], a, b)
        };
        let e = build::connect(
            &mut canvas,
            &points,
            Some(Bound {
                id: &a.1,
                rect: a.2,
                row: None,
            }),
            Some(Bound {
                id: &b.1,
                rect: b.2,
                row: None,
            }),
        );
        pin(&mut e.bindings, a.2, a.0, b.2, b.0);
        e.label = Some(text).filter(|t| !t.is_empty());
        e.style.dash = if m.dashed { Dash::Dashed } else { Dash::Solid };
        let start = m.both.then_some(Arrowhead::Arrow);
        build::heads(
            &mut e.style,
            start,
            Some(m.head).filter(|h| *h != Arrowhead::None),
        );
    }
    if let Some(t) = s.title.as_deref().filter(|t| !t.is_empty()) {
        build::add_title(&mut canvas, t);
    }
    canvas
}

/// How far right of its lifeline a message to itself reaches, so its label clears the line.
fn loop_reach(label: f32) -> f32 {
    (label / 2.0 + 14.0).max(40.0)
}

/// Messages always hold their height on a lifeline.
fn pin(bindings: &mut Option<Bindings>, a: [f32; 4], p: [f32; 2], b: [f32; 4], q: [f32; 2]) {
    let at = |r: [f32; 4], p: [f32; 2]| {
        let f = |v: f32, s: f32, l: f32| {
            if l > 0.01 {
                ((v - s) / l).clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        Anchor::At([f(p[0], r[0], r[2]), f(p[1], r[1], r[3])])
    };
    if let Some(bindings) = bindings {
        bindings.start_anchor = Some(at(a, p));
        bindings.end_anchor = Some(at(b, q));
    }
}

#[cfg(test)]
mod tests {
    use super::super::open;
    use super::*;

    fn read(text: &str) -> Sequence {
        parse(&open(text).unwrap())
    }

    #[test]
    fn participants_messages_and_activation() {
        let s = read(
            "sequenceDiagram\nautonumber\nactor U as Customer\nparticipant A as API\nU->>+A: GET /x\nA-->>-U: 200: ok\nA-xB: lost\nA-)B: async\nA->>A: think",
        );
        assert_eq!(
            s.people
                .iter()
                .map(|p| p.label.as_str())
                .collect::<Vec<_>>(),
            ["Customer", "API", "B"]
        );
        assert!(s.people[0].actor);
        let m: Vec<&Message> = s
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Message(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(m.len(), 5);
        assert!(m[0].activate && m[1].deactivate && m[1].dashed);
        assert_eq!(m[1].text, "2. 200: ok");
        assert_eq!(m[2].head, Arrowhead::Bar);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    }

    #[test]
    fn frames_notes_boxes_and_lives() {
        let s = read(
            "sequenceDiagram\nbox Aqua Team\nparticipant A\nend\nparticipant B\nloop Every minute\nA->>B: hi\nalt ok\nB->>A: yes\nelse bad\nB->>A: no\nend\nend\nNote over A,B: both\nNote right of B: one\nrect rgb(200, 255, 200)\nA->B: x\nend\ncreate participant C\nA->>C: new\ndestroy C\nC->>A: bye",
        );
        assert_eq!(s.groups, [("Team".to_owned(), Some("#00ffff".to_owned()))]);
        assert_eq!(s.people[0].group, Some(0));
        assert_eq!(s.people[1].group, None);
        assert_eq!(
            s.events
                .iter()
                .filter(|e| matches!(e, Event::Open { .. }))
                .count(),
            3
        );
        assert_eq!(
            s.events.iter().filter(|e| matches!(e, Event::End)).count(),
            3
        );
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    }

    #[test]
    fn drawn_messages_are_bound_and_level() {
        let s = read(
            "sequenceDiagram\nA->>+B: one\nB->>C: two\nC-->>B: three\nB-->>-A: four\nA->>A: self",
        );
        let c = draw(&s, Hand::Clean);
        let arrows: Vec<_> = c.elements.iter().filter(|e| e.kind == "arrow").collect();
        assert_eq!(arrows.len(), 5);
        for a in &arrows[..4] {
            assert!(a.h < 0.01 && a.w > 40.0);
            let b = a.bindings.as_ref().unwrap();
            assert!(matches!(b.start_anchor, Some(Anchor::At(_))));
            assert!(c.elements.iter().any(|e| Some(&e.id) == b.end_id.as_ref()));
        }
        assert!(arrows.windows(2).all(|w| w[0].y < w[1].y));
    }
    #[test]
    fn larger_native_limits_and_message_line_ranges_are_supported() {
        let mut text = String::from("sequenceDiagram\n");
        for i in 0..60 {
            text.push_str(&format!("participant P{i} as Person {i}\n"));
        }
        text.push_str("P0->>P59: wide\n");
        let s = parse(&open(&text).unwrap());
        assert_eq!(s.people.len(), 60);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);

        let source = "---\ntitle: Demo\n---\nsequenceDiagram\n%% comment\nparticipant A as Alice\nautonumber\nA->>B: one\nNote over A,B: note\nB-->>A: two\n";
        assert_eq!(source_message_ranges(source), vec![(7, 8), (9, 10)]);
        assert!(source_message_ranges("flowchart LR\nA-->B\n").is_empty());
    }
}
