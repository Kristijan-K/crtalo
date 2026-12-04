//! The timeline element: lanes, tracks and events over time, written as plain text.
//!
//! The source is parsed once and laid out as ordinary elements in world coordinates, so render,
//! export and replay share their drawing code with every other kind. Timelines ignore rotation.
use crate::geometry::Point;
use crate::scene::{Align, Dash, Element, Style};
use std::collections::HashMap;

pub const MAX_LANES: usize = 30;
pub const MAX_TRACKS: usize = 100;
pub const MAX_EVENTS: usize = 1_000;
pub const MAX_CHARS: usize = 100_000;
const MAX_LABEL: usize = 120;
const PALETTE: [&str; 8] = [
    "#e03131", "#1971c2", "#2f9e44", "#f08c00", "#7048e8", "#0c8599", "#c2255c", "#5c940d",
];
const BANDS: [&str; 2] = ["#f1f3f5", "#f8f9fa"];
const AXIS: &str = "#8e9bb3";
const NOW: &str = "#e03131";

/// The text a new timeline starts with, so an inserted timeline shows what the source looks like.
pub const EXAMPLE: &str = "timeline
lane home Home
lane school School
lane work Work
track ana #e03131 Ana
track ivo #1971c2 Ivo
1990 start ana home Born
1996 move ana school School
2008 move ana work First job
2012 split ana ivo work Ivo joins
2019 move ivo home Leaves
2024 end ivo Retires
2025 event ana Promotion
";

/// Left of the plot, where tick labels sit.
const GUTTER: f32 = 64.0;
/// Above the plot, where lane titles sit.
const HEADER: f32 = 36.0;
const FOOTER: f32 = 24.0;
const MARGIN: f32 = 16.0;
/// The axis line, in the gutter.
const AXIS_X: f32 = GUTTER - 4.0;
/// A transition's curve takes this share of its gap, the free stretch of track beside its event.
const ROOM_SHARE: f32 = 0.6;
/// It never takes more than this share, so consecutive curves on one track cannot overlap.
const FREE_SHARE: f32 = 0.9;
/// The shortest and longest a transition's curve runs in the time direction, in local units.
const MIN_SHIFT: f32 = 24.0;
const MAX_SHIFT: f32 = 120.0;
/// Padding around a label's text for its background, and the background's corner radius.
const BACKING_PAD_X: f32 = 3.0;
const BACKING_PAD_Y: f32 = 1.0;
const BACKING_CORNER: f32 = 3.0;
/// The fill of the header, and of any text that sits outside a lane band.
const PAPER_BAND: &str = "#f8f9fa";
const LABEL_TEXT: f32 = 12.0;
const TITLE_TEXT: f32 = 14.0;
/// Line height of text, as a multiple of its size (as the renderer lays it out).
const LINE_HEIGHT: f32 = 1.3;
/// The average advance of a character of sans text, in ems. Used to size backgrounds: layout has
/// no fonts, so the estimate errs a little wide.
const GLYPH_EM: f32 = 0.6;
/// The threads style: its night, its axis and text, and the text of its labels and names.
const BACKGROUND: &str = "#0b1020";
const THREAD_AXIS: &str = "#3a4566";
const THREAD_TEXT: &str = "#6b7394";
const THREAD_LABEL: &str = "#aab3cf";
/// Each thread sways by this much, with a period of this many units, blended to nothing at bends.
const WAVE_AMPLITUDE: f32 = 5.0;
const WAVE_PERIOD: f32 = 220.0;
const WAVE_BLEND: f32 = 12.0;
/// During a replay the present sits this share of the plot from its future edge.
const FOLLOW_SHARE: f32 = 0.28;
const HEAD_RADIUS: f32 = 5.0;
const DOT_THREADS: f32 = 3.0;
/// How far a head's name sits above it, toward the future, and the name's size.
const NAME_OFFSET: f32 = 16.0;
const NAME_TEXT: f32 = 13.0;
/// How far a track still alive at the end runs past the last time.
const TAIL: f32 = 8.0;
/// Spacing of the sampled track lines.
const STEP: f32 = 4.0;
const DOT: f32 = 6.0;
/// Half the length of an end bar.
const BAR: f32 = 7.0;
const LABEL_WIDTH: f32 = 180.0;
const LABEL_HEIGHT: f32 = 18.0;
const LABEL_GAP: f32 = 10.0;
/// The least distance between two tick labels, in local units.
const TICK_GAP: f32 = 16.0;

/// Which way later times lie on the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// Earliest at the bottom.
    #[default]
    Up,
    Down,
}

impl Direction {
    /// -1 when later times are higher on the page, +1 when they are lower.
    fn sign(self) -> f32 {
        match self {
            Direction::Up => -1.0,
            Direction::Down => 1.0,
        }
    }
}

/// How a timeline is drawn: as lanes of a chart, or as threads rising through time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// Lanes as columns, tracks as lines inside them, on paper.
    #[default]
    Chart,
    /// Each track its own glowing thread on a night sky, its name riding on its head.
    Threads,
}

/// A column of the timeline, such as a place or a team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lane {
    pub id: String,
    pub label: String,
}

/// An entity that lives across time, drawn as a coloured line inside a lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub colour: String,
    pub label: String,
}

/// What happens to a track at one time. Indices refer to the timeline's tracks and lanes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Start {
        track: usize,
        lane: usize,
    },
    Event {
        track: usize,
    },
    Move {
        track: usize,
        lane: usize,
    },
    /// A new track branches off the track. Without a lane it stays in the parent's current lane.
    Split {
        track: usize,
        new: usize,
        lane: Option<usize>,
    },
    /// The track joins the other one and ends.
    Merge {
        track: usize,
        into: usize,
    },
    End {
        track: usize,
    },
}

/// One line of the source, once its names are resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub t: f32,
    pub action: Action,
    pub label: String,
}

/// A parsed timeline. Events are sorted by time; equal times keep their source order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub lanes: Vec<Lane>,
    pub tracks: Vec<Track>,
    pub events: Vec<Event>,
    pub direction: Direction,
    pub t_min: f32,
    pub t_max: f32,
    pub look: Look,
    /// Whether the source declared its lanes. In threads style without them, each track has a column
    /// of its own, held in `lanes` but never titled.
    pub lanes_declared: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Start,
    Event,
    Move,
    Split,
    Merge,
    End,
}

impl Verb {
    fn parse(word: &str) -> Option<Verb> {
        Some(match word {
            "start" => Verb::Start,
            "event" => Verb::Event,
            "move" => Verb::Move,
            "split" => Verb::Split,
            "merge" => Verb::Merge,
            "end" => Verb::End,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Verb::Start => "start",
            Verb::Event => "event",
            Verb::Move => "move",
            Verb::Split => "split",
            Verb::Merge => "merge",
            Verb::End => "end",
        }
    }
}

/// An event line as read, before its names are looked up.
struct Step {
    t: f32,
    line: usize,
    verb: Verb,
    args: String,
}

/// The state of a track while the events are checked in time order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Waiting,
    Alive,
    Ended,
}

/// What the source has declared, collected line by line.
#[derive(Default)]
struct Draft {
    direction: Direction,
    look: Look,
    lanes: Vec<Lane>,
    lane_ids: HashMap<String, usize>,
    tracks: Vec<Track>,
    track_ids: HashMap<String, usize>,
    steps: Vec<Step>,
    /// Whether a line other than blanks and comments has been read.
    content: bool,
}

/// Splits off the first whitespace-separated word. The rest is trimmed at both ends.
fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim();
    match text.find(char::is_whitespace) {
        Some(i) => (&text[..i], text[i..].trim()),
        None => (text, ""),
    }
}

/// Takes the next word of the rest of a line, or says what was missing.
fn take<'a>(rest: &mut &'a str, line: usize, verb: &str, what: &str) -> Result<&'a str, String> {
    let (word, after) = split_word(*rest);
    if word.is_empty() {
        return Err(format!("line {line}: {verb} needs a {what}"));
    }
    *rest = after;
    Ok(word)
}

fn check_id(line: usize, what: &str, id: &str) -> Result<(), String> {
    let ok = (1..=40).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "line {line}: {what} needs an id of 1 to 40 letters, digits, '_' or '-'"
        ))
    }
}

/// The label given, or the default when none is.
fn label_or(line: usize, label: &str, default: &str) -> Result<String, String> {
    if label.chars().count() > MAX_LABEL {
        Err(format!(
            "line {line}: label is longer than {MAX_LABEL} characters"
        ))
    } else if label.is_empty() {
        Ok(default.to_owned())
    } else {
        Ok(label.to_owned())
    }
}

fn is_colour(word: &str) -> bool {
    word.strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
}

impl Draft {
    /// Reads one line of the source.
    fn line(&mut self, number: usize, raw: &str) -> Result<(), String> {
        let text = raw.trim();
        if text.is_empty() || text.starts_with("//") {
            return Ok(());
        }
        let (word, rest) = split_word(text);
        let first = !self.content;
        self.content = true;
        if first && rest.is_empty() && word.eq_ignore_ascii_case("timeline") {
            return Ok(());
        }
        match word {
            "direction" => self.direction(number, rest),
            "style" => self.style(number, rest),
            "lane" => self.lane(number, rest),
            "track" => self.track(number, rest),
            _ => self.step(number, word, rest),
        }
    }

    fn direction(&mut self, line: usize, rest: &str) -> Result<(), String> {
        self.direction = match rest {
            "up" => Direction::Up,
            "down" => Direction::Down,
            _ => return Err(format!("line {line}: direction must be up or down")),
        };
        Ok(())
    }

    fn style(&mut self, line: usize, rest: &str) -> Result<(), String> {
        self.look = match rest {
            "chart" => Look::Chart,
            "threads" => Look::Threads,
            _ => return Err(format!("line {line}: style must be chart or threads")),
        };
        Ok(())
    }

    fn lane(&mut self, line: usize, rest: &str) -> Result<(), String> {
        let (id, label) = split_word(rest);
        check_id(line, "lane", id)?;
        if self.lane_ids.contains_key(id) {
            return Err(format!("line {line}: lane {id} is already declared"));
        }
        if self.lanes.len() >= MAX_LANES {
            return Err(format!("line {line}: more than {MAX_LANES} lanes"));
        }
        let label = label_or(line, label, id)?;
        self.lane_ids.insert(id.to_owned(), self.lanes.len());
        self.lanes.push(Lane {
            id: id.to_owned(),
            label,
        });
        Ok(())
    }

    fn track(&mut self, line: usize, rest: &str) -> Result<(), String> {
        let (id, mut tail) = split_word(rest);
        check_id(line, "track", id)?;
        if self.track_ids.contains_key(id) {
            return Err(format!("line {line}: track {id} is already declared"));
        }
        if self.tracks.len() >= MAX_TRACKS {
            return Err(format!("line {line}: more than {MAX_TRACKS} tracks"));
        }
        let mut colour = PALETTE[self.tracks.len() % PALETTE.len()].to_owned();
        let (word, after) = split_word(tail);
        if word.starts_with('#') {
            if !is_colour(word) {
                return Err(format!("line {line}: colour must look like #rrggbb"));
            }
            colour = word.to_owned();
            tail = after;
        }
        let label = label_or(line, tail, id)?;
        self.track_ids.insert(id.to_owned(), self.tracks.len());
        self.tracks.push(Track {
            id: id.to_owned(),
            colour,
            label,
        });
        Ok(())
    }

    fn step(&mut self, line: usize, word: &str, rest: &str) -> Result<(), String> {
        let t: f64 = word
            .parse()
            .map_err(|_| format!("line {line}: unknown keyword '{word}'"))?;
        let t = t as f32;
        if !t.is_finite() {
            return Err(format!("line {line}: time must be a finite number"));
        }
        let (verb, args) = split_word(rest);
        if verb.is_empty() {
            return Err(format!("line {line}: missing action after the time"));
        }
        let Some(verb) = Verb::parse(verb) else {
            return Err(format!("line {line}: unknown keyword '{verb}'"));
        };
        if self.steps.len() >= MAX_EVENTS {
            return Err(format!("line {line}: more than {MAX_EVENTS} events"));
        }
        self.steps.push(Step {
            t,
            line,
            verb,
            args: args.to_owned(),
        });
        Ok(())
    }

    fn track_ref(&self, line: usize, id: &str) -> Result<usize, String> {
        self.track_ids
            .get(id)
            .copied()
            .ok_or_else(|| format!("line {line}: track {id} is not declared"))
    }

    fn lane_ref(&self, line: usize, id: &str) -> Result<usize, String> {
        self.lane_ids
            .get(id)
            .copied()
            .ok_or_else(|| format!("line {line}: lane {id} is not declared"))
    }

    /// Looks up the names of one event line. With `implicit` lanes (threads style, no lanes
    /// declared), each track is its own lane, so a start needs no lane and a split's new track gets
    /// a column of its own.
    fn resolve(&self, step: &Step, implicit: bool) -> Result<Event, String> {
        let (line, verb) = (step.line, step.verb.name());
        let mut rest = step.args.as_str();
        let action = match step.verb {
            Verb::Start if implicit => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                Action::Start { track, lane: track }
            }
            Verb::Start => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                let lane = self.lane_ref(line, take(&mut rest, line, verb, "lane")?)?;
                Action::Start { track, lane }
            }
            Verb::Event => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                Action::Event { track }
            }
            Verb::Move => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                let lane = self.lane_ref(line, take(&mut rest, line, verb, "lane")?)?;
                Action::Move { track, lane }
            }
            Verb::Split => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                let new = self.track_ref(line, take(&mut rest, line, verb, "new track")?)?;
                let (word, after) = split_word(rest);
                let lane = if implicit {
                    Some(new)
                } else {
                    self.lane_ids.get(word).copied()
                };
                if !implicit && lane.is_some() {
                    rest = after;
                }
                Action::Split { track, new, lane }
            }
            Verb::Merge => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                let into = self.track_ref(line, take(&mut rest, line, verb, "track to join")?)?;
                Action::Merge { track, into }
            }
            Verb::End => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                Action::End { track }
            }
        };
        Ok(Event {
            t: step.t,
            action,
            label: label_or(line, rest, "")?,
        })
    }

    fn finish(self) -> Result<Timeline, String> {
        let lanes_declared = !self.lanes.is_empty();
        let implicit = self.look == Look::Threads && !lanes_declared;
        let mut events = Vec::with_capacity(self.steps.len());
        for step in &self.steps {
            events.push((step.line, self.resolve(step, implicit)?));
        }
        // A stable sort: events at the same time keep the order they were written in.
        events.sort_by(|a, b| a.1.t.total_cmp(&b.1.t));
        check_order(&events, &self.tracks)?;
        let events: Vec<Event> = events.into_iter().map(|(_, e)| e).collect();
        let (t_min, t_max) = events
            .iter()
            .fold(None, |range: Option<(f32, f32)>, e| {
                Some(match range {
                    Some((lo, hi)) => (lo.min(e.t), hi.max(e.t)),
                    None => (e.t, e.t),
                })
            })
            .unwrap_or((0.0, 0.0));
        let lanes = if implicit {
            self.tracks
                .iter()
                .map(|t| Lane {
                    id: t.id.clone(),
                    label: t.label.clone(),
                })
                .collect()
        } else {
            self.lanes
        };
        Ok(Timeline {
            lanes,
            tracks: self.tracks,
            events,
            direction: self.direction,
            t_min,
            t_max,
            look: self.look,
            lanes_declared,
        })
    }
}

/// Checks each event against the state its track is in, in time order.
fn check_order(events: &[(usize, Event)], tracks: &[Track]) -> Result<(), String> {
    let mut state = vec![State::Waiting; tracks.len()];
    let alive = |state: &[State], line: usize, track: usize| match state[track] {
        State::Alive => Ok(()),
        State::Waiting => Err(format!(
            "line {line}: track {} has not started",
            tracks[track].id
        )),
        State::Ended => Err(format!("line {line}: track {} has ended", tracks[track].id)),
    };
    for (line, event) in events {
        let line = *line;
        match event.action {
            Action::Start { track, .. } => {
                if state[track] != State::Waiting {
                    return Err(format!(
                        "line {line}: track {} has already started",
                        tracks[track].id
                    ));
                }
                state[track] = State::Alive;
            }
            Action::Event { track } | Action::Move { track, .. } => alive(&state, line, track)?,
            Action::Split { track, new, .. } => {
                alive(&state, line, track)?;
                if state[new] != State::Waiting {
                    return Err(format!(
                        "line {line}: track {} has already started",
                        tracks[new].id
                    ));
                }
                state[new] = State::Alive;
            }
            Action::Merge { track, into } => {
                alive(&state, line, track)?;
                if track == into {
                    return Err(format!(
                        "line {line}: track {} cannot merge into itself",
                        tracks[track].id
                    ));
                }
                alive(&state, line, into)?;
                state[track] = State::Ended;
            }
            Action::End { track } => {
                alive(&state, line, track)?;
                state[track] = State::Ended;
            }
        }
    }
    Ok(())
}

/// Parses timeline source. Errors name the 1-based line they come from.
pub fn parse(text: &str) -> Result<Timeline, String> {
    if text.chars().count() > MAX_CHARS {
        return Err(format!("timeline is longer than {MAX_CHARS} characters"));
    }
    let mut draft = Draft::default();
    for (index, line) in text.lines().enumerate() {
        draft.line(index + 1, line)?;
    }
    draft.finish()
}

/// Where times sit on the page, in local units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    top: f32,
    bottom: f32,
    t_min: f32,
    span: f32,
    sign: f32,
}

impl Scale {
    fn new(tl: &Timeline, top: f32, bottom: f32) -> Self {
        let span = tl.t_max - tl.t_min;
        Scale {
            top,
            bottom,
            t_min: tl.t_min,
            span: if span > 0.0 { span } else { 1.0 },
            sign: tl.direction.sign(),
        }
    }

    /// The height of a time. Earliest is at the bottom when the direction is up.
    pub fn y(&self, t: f32) -> f32 {
        let f = (t - self.t_min) / self.span;
        if self.sign < 0.0 {
            self.bottom - f * (self.bottom - self.top)
        } else {
            self.top + f * (self.bottom - self.top)
        }
    }

    /// The direction later times move in on the page: -1 for up, +1 for down.
    pub fn sign(&self) -> f32 {
        self.sign
    }
}

/// A lane's background and its title, which sits centred in the header.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub rect: [f32; 4],
    pub title: String,
    pub fill: &'static str,
    /// Where the title's text is, for its background.
    pub title_ink: [f32; 4],
}

/// A time label on the axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    pub t: f32,
    pub y: f32,
    pub text: String,
}

/// One track's whole line, in the order it was drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub track: usize,
    pub colour: String,
    pub points: Vec<Point>,
}

/// A dot on a track, or an end bar.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub t: f32,
    pub at: Point,
    /// The track the mark is on, which decides its colour and its wave.
    pub track: usize,
    pub colour: String,
    pub bar: bool,
}

/// An event's label, inside its box. Right aligned when it sits left of its dot.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub t: f32,
    pub rect: [f32; 4],
    pub align_right: bool,
    pub text: String,
    /// Where the text itself is, for its background.
    pub ink: [f32; 4],
    /// Whether the threads style shows this label: it belongs to an end or an explicit event.
    pub lead: bool,
}

/// Everything a timeline draws, in local coordinates with the element's top left at the origin.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Left, top, right and bottom of the plot.
    pub plot: [f32; 4],
    pub scale: Scale,
    pub bands: Vec<Band>,
    pub axis: [Point; 2],
    /// The clock's line: from the earliest time to the latest.
    pub span: [Point; 2],
    pub ticks: Vec<Tick>,
    pub runs: Vec<Run>,
    pub marks: Vec<Mark>,
    pub labels: Vec<Label>,
    pub look: Look,
    pub lanes_declared: bool,
    /// Per track, the y spans where its lines bend. The threads style keeps its waves off them.
    pub bends: Vec<Vec<(f32, f32)>>,
}

/// Which slot each track has in each lane, and how many slots each lane has.
struct Slots {
    of: HashMap<(usize, usize), usize>,
    counts: Vec<usize>,
}

impl Slots {
    /// Gives the track a slot in the lane, unless it already has one.
    fn enter(&mut self, track: usize, lane: usize) {
        if self.of.contains_key(&(track, lane)) {
            return;
        }
        if let Some(count) = self.counts.get_mut(lane) {
            self.of.insert((track, lane), *count);
            *count += 1;
        }
    }

    fn slot(&self, track: usize, lane: usize) -> usize {
        self.of.get(&(track, lane)).copied().unwrap_or(0)
    }

    fn count(&self, lane: usize) -> usize {
        self.counts.get(lane).copied().unwrap_or(0)
    }
}

/// The lane each event happens in, and the slots of every track. Slots are fixed by the events
/// alone, so a track's line never moves while it stays in one lane.
fn settle(tl: &Timeline) -> (Vec<usize>, Slots) {
    let mut now = vec![0usize; tl.tracks.len()];
    let mut slots = Slots {
        of: HashMap::new(),
        counts: vec![0; tl.lanes.len().max(1)],
    };
    let mut lanes = Vec::with_capacity(tl.events.len());
    for event in &tl.events {
        let lane = match event.action {
            Action::Start { track, lane } | Action::Move { track, lane } => {
                slots.enter(track, lane);
                now[track] = lane;
                lane
            }
            Action::Split { track, new, lane } => {
                let lane = lane.unwrap_or(now[track]);
                slots.enter(new, lane);
                now[new] = lane;
                lane
            }
            Action::Event { track } | Action::Merge { track, .. } | Action::End { track } => {
                now[track]
            }
        };
        lanes.push(lane);
    }
    (lanes, slots)
}

/// Appends straight points from the end of the path, every STEP units, to the given point.
fn line_to(path: &mut Vec<Point>, to: Point) {
    let Some(from) = path.last().copied() else {
        path.push(to);
        return;
    };
    let length = (to[0] - from[0]).hypot(to[1] - from[1]);
    if length <= f32::EPSILON {
        return;
    }
    let n = (length / STEP).ceil().clamp(1.0, 2_000.0) as usize;
    for k in 1..=n {
        let f = k as f32 / n as f32;
        path.push([
            from[0] + (to[0] - from[0]) * f,
            from[1] + (to[1] - from[1]) * f,
        ]);
    }
}

/// Appends an S-curve from the end of the path to the given point. Both ends are vertical, so the
/// line leaves its track along the time direction and arrives in its new place the same way.
fn curve_to(path: &mut Vec<Point>, to: Point) {
    let Some(from) = path.last().copied() else {
        path.push(to);
        return;
    };
    let mid = (from[1] + to[1]) / 2.0;
    let length = (to[1] - from[1]).abs() + (to[0] - from[0]).abs();
    let n = (length / STEP).ceil().clamp(2.0, 2_000.0) as usize;
    let (c1, c2) = ([from[0], mid], [to[0], mid]);
    for k in 1..=n {
        let u = k as f32 / n as f32;
        let v = 1.0 - u;
        let at = |i: usize| {
            v * v * v * from[i]
                + 3.0 * v * v * u * c1[i]
                + 3.0 * v * u * u * c2[i]
                + u * u * u * to[i]
        };
        path.push([at(0), at(1)]);
    }
}

/// The label box beside an anchor, kept inside the element. Returns the box and whether the
/// label sits left of its anchor, which puts its text right aligned against the dot.
fn label_box(w: f32, [x, y]: Point) -> ([f32; 4], bool) {
    let width = LABEL_WIDTH.min(w.max(1.0));
    let right_side = x <= w * 2.0 / 3.0;
    let start = if right_side {
        x + LABEL_GAP
    } else {
        x - LABEL_GAP - width
    };
    let start = start.clamp(0.0, (w - width).max(0.0));
    (
        [
            start,
            y - LABEL_HEIGHT / 2.0,
            start + width,
            y + LABEL_HEIGHT / 2.0,
        ],
        !right_side,
    )
}

/// Marks and labels, collected as the events are walked.
struct Notes {
    w: f32,
    colours: Vec<String>,
    marks: Vec<Mark>,
    labels: Vec<Label>,
}

impl Notes {
    /// Notes a dot (or an end bar) on a track at a time, with its label when it has one. `lead`
    /// marks the labels the threads style shows: those of ends and explicit events.
    fn note(&mut self, track: usize, t: f32, at: Point, bar: bool, text: &str, lead: bool) {
        let colour = self.colours.get(track).cloned().unwrap_or_default();
        self.marks.push(Mark {
            t,
            at,
            track,
            colour,
            bar,
        });
        if !text.is_empty() {
            let (rect, align_right) = label_box(self.w, at);
            let width = text_width(text, LABEL_TEXT).min(LABEL_WIDTH);
            self.labels.push(Label {
                t,
                rect,
                align_right,
                text: text.to_owned(),
                ink: ink_box(rect, width, align_right, at[1], LABEL_TEXT),
                lead,
            });
        }
    }
}

/// The span between two heights, lowest first.
fn span(a: f32, b: f32) -> (f32, f32) {
    (a.min(b), a.max(b))
}

/// For each event, the times of the neighbours of the track it changes: the previous event of
/// that track and the next one. A split's new track has no previous event of its own, and a
/// merging track has no next one.
fn neighbours(tl: &Timeline) -> Vec<(Option<f32>, Option<f32>)> {
    let mut out = vec![(None, None); tl.events.len()];
    let mut last: Vec<Option<f32>> = vec![None; tl.tracks.len()];
    for (i, event) in tl.events.iter().enumerate() {
        match event.action {
            Action::Start { track, .. } | Action::Event { track } => last[track] = Some(event.t),
            Action::Move { track, .. } | Action::Merge { track, .. } => {
                out[i].0 = last[track];
                last[track] = Some(event.t);
            }
            Action::Split { track, new, .. } => {
                last[track] = Some(event.t);
                last[new] = Some(event.t);
            }
            Action::End { track } => last[track] = None,
        }
    }
    let mut next: Vec<Option<f32>> = vec![None; tl.tracks.len()];
    for (i, event) in tl.events.iter().enumerate().rev() {
        match event.action {
            Action::Start { track, .. } | Action::Event { track } | Action::End { track } => {
                next[track] = Some(event.t)
            }
            Action::Move { track, .. } | Action::Merge { track, .. } => {
                out[i].1 = next[track];
                next[track] = Some(event.t);
            }
            Action::Split { track, new, .. } => {
                out[i].1 = next[new];
                next[new] = Some(event.t);
                next[track] = Some(event.t);
            }
        }
    }
    out
}

/// How far each event's curve runs in the time direction, in local units, for the events that move a
/// line (zero for the rest). An arriving curve, a move's or a merge's, takes its height from the gap
/// to the track's previous event. A split's new track takes it from the gap to its next event. A
/// curve takes 60% of its gap, within 24 and 120 units, and never more than 90% of it.
fn transition_heights(tl: &Timeline, scale: &Scale) -> Vec<f32> {
    neighbours(tl)
        .into_iter()
        .zip(&tl.events)
        .map(|((before, after), event)| {
            let y = scale.y(event.t);
            let gap = match event.action {
                Action::Move { .. } | Action::Merge { .. } => {
                    (y - scale.y(before.unwrap_or(tl.t_min))).abs()
                }
                Action::Split { .. } => (scale.y(after.unwrap_or(tl.t_max)) - y).abs(),
                Action::Start { .. } | Action::Event { .. } | Action::End { .. } => return 0.0,
            };
            (ROOM_SHARE * gap)
                .clamp(MIN_SHIFT, MAX_SHIFT)
                .min(FREE_SHARE * gap)
        })
        .collect()
}

/// Lays the timeline out for a box of the given size. Pure: the same input gives the same layout.
pub fn layout(tl: &Timeline, w: f32, h: f32) -> Layout {
    let left = GUTTER;
    let right = (w - MARGIN).max(left + 1.0);
    let top = HEADER;
    let bottom = (h - FOOTER).max(top + 1.0);
    let scale = Scale::new(tl, top, bottom);
    let lane_w = (right - left) / tl.lanes.len().max(1) as f32;
    let (lane_of, slots) = settle(tl);
    let lane_left = |lane: usize| left + lane as f32 * lane_w;
    let x_of = |track: usize, lane: usize| {
        let n = slots.count(lane) as f32;
        lane_left(lane) + lane_w * (slots.slot(track, lane) as f32 + 1.0) / (n + 1.0)
    };
    let s = scale.sign();
    let heights = transition_heights(tl, &scale);
    let mut notes = Notes {
        w,
        colours: tl.tracks.iter().map(|t| t.colour.clone()).collect(),
        marks: Vec::new(),
        labels: Vec::new(),
    };
    // Each track's x while it is alive, and its line.
    let mut alive: Vec<Option<f32>> = vec![None; tl.tracks.len()];
    let mut paths: Vec<Vec<Point>> = vec![Vec::new(); tl.tracks.len()];
    let mut bends: Vec<Vec<(f32, f32)>> = vec![Vec::new(); tl.tracks.len()];
    for (i, event) in tl.events.iter().enumerate() {
        let y = scale.y(event.t);
        let lane = lane_of.get(i).copied().unwrap_or(0);
        let label = event.label.as_str();
        match event.action {
            Action::Start { track, .. } => {
                let at = [x_of(track, lane), y];
                alive[track] = Some(at[0]);
                paths[track] = vec![at];
                notes.note(track, event.t, at, false, label, false);
            }
            Action::Event { track } => {
                if let Some(x) = alive[track] {
                    notes.note(track, event.t, [x, y], false, label, true);
                }
            }
            Action::Move { track, .. } => {
                // The curve leaves the old lane a height in the past and arrives in the new lane
                // at the event, where the dot sits.
                let Some(x) = alive[track] else { continue };
                let h = heights[i];
                let to = x_of(track, lane);
                line_to(&mut paths[track], [x, y - s * h]);
                curve_to(&mut paths[track], [to, y]);
                bends[track].push(span(y - s * h, y));
                alive[track] = Some(to);
                notes.note(track, event.t, [to, y], false, label, false);
            }
            Action::Split { track, new, .. } => {
                // The new track leaves the parent's line at the event and reaches its own lane a
                // height in the future.
                let Some(x) = alive[track] else { continue };
                let at = [x, y];
                line_to(&mut paths[track], at);
                notes.note(track, event.t, at, false, label, false);
                let to = x_of(new, lane);
                let h = heights[i];
                paths[new] = vec![at];
                curve_to(&mut paths[new], [to, y + s * h]);
                bends[new].push(span(y, y + s * h));
                alive[new] = Some(to);
            }
            Action::Merge { track, into } => {
                // The merging track leaves its lane a height in the past and reaches the target's
                // lane at the event, where the dot sits.
                let Some(x) = alive[track] else { continue };
                let to = alive[into].unwrap_or(x);
                let h = heights[i];
                line_to(&mut paths[track], [x, y - s * h]);
                curve_to(&mut paths[track], [to, y]);
                bends[track].push(span(y - s * h, y));
                notes.note(into, event.t, [to, y], false, label, false);
                alive[track] = None;
            }
            Action::End { track } => {
                let Some(x) = alive[track] else { continue };
                line_to(&mut paths[track], [x, y]);
                notes.note(track, event.t, [x, y], true, label, true);
                alive[track] = None;
            }
        }
    }
    // A track still alive runs on to the last time, a little past it.
    let tail = scale.y(tl.t_max) + scale.sign() * TAIL;
    for (track, x) in alive.iter().enumerate() {
        let Some(x) = *x else { continue };
        let Some(last) = paths[track].last().copied() else {
            continue;
        };
        if (tail - last[1]) * scale.sign() > 0.0 {
            line_to(&mut paths[track], [x, tail]);
        }
    }
    let runs = paths
        .into_iter()
        .enumerate()
        .filter(|(_, points)| points.len() >= 2)
        .map(|(track, points)| Run {
            track,
            colour: tl.tracks[track].colour.clone(),
            points,
        })
        .collect();
    let bands = tl
        .lanes
        .iter()
        .enumerate()
        .map(|(i, lane)| {
            let (l, r) = (lane_left(i), lane_left(i) + lane_w);
            let (cx, width) = (
                (l + r) / 2.0,
                text_width(&lane.label, TITLE_TEXT).min(lane_w),
            );
            Band {
                rect: [l, 0.0, r, h],
                title: lane.label.clone(),
                fill: BANDS[i % BANDS.len()],
                title_ink: ink_box(
                    [cx - width / 2.0, 0.0, cx + width / 2.0, 0.0],
                    width,
                    false,
                    HEADER / 2.0,
                    TITLE_TEXT,
                ),
            }
        })
        .collect();
    let mut times: Vec<f32> = tl.events.iter().map(|e| e.t).collect();
    times.sort_by(f32::total_cmp);
    times.dedup();
    let mut ticks: Vec<Tick> = Vec::new();
    for t in times {
        let y = scale.y(t);
        if ticks
            .last()
            .is_some_and(|prev| (y - prev.y).abs() < TICK_GAP)
        {
            continue;
        }
        ticks.push(Tick {
            t,
            y,
            text: format_time(t),
        });
    }
    Layout {
        plot: [left, top, right, bottom],
        scale,
        bands,
        axis: [[AXIS_X, top], [AXIS_X, bottom]],
        span: [[AXIS_X, scale.y(tl.t_min)], [AXIS_X, scale.y(tl.t_max)]],
        ticks,
        runs,
        marks: notes.marks,
        labels: notes.labels,
        look: tl.look,
        lanes_declared: tl.lanes_declared,
        bends,
    }
}

/// A time as a reader would write it: whole numbers without decimals, otherwise two places at most.
pub fn format_time(t: f32) -> String {
    let text = format!("{t:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The part of a track's line that lies on the past side of the now line at the cut.
fn cut_path(points: &[Point], cut: f32, sign: f32) -> Vec<Point> {
    let past = |p: &Point| (p[1] - cut) * sign <= 0.0;
    let mut out = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        if i > 0 {
            let q = points[i - 1];
            if past(&q) != past(&p) {
                let f = (cut - q[1]) / (p[1] - q[1]);
                out.push([q[0] + (p[0] - q[0]) * f, cut]);
            }
        }
        if past(&p) {
            out.push(p);
        }
    }
    out
}

/// Builds the ordinary elements that draw one timeline, in world coordinates.
struct Parts<'a> {
    owner: &'a Element,
    out: Vec<Element>,
}

impl Parts<'_> {
    /// Adds one element at the given local box.
    fn child(
        &mut self,
        kind: &str,
        [l, t, r, b]: [f32; 4],
        label: Option<String>,
        mut style: Style,
        points: Vec<Point>,
    ) {
        style.opacity = self.owner.style.opacity;
        let id = format!("{}::tl{}", self.owner.id, self.out.len());
        self.out.push(Element {
            id,
            kind: kind.into(),
            x: self.owner.x + l,
            y: self.owner.y + t,
            w: r - l,
            h: b - t,
            label,
            style,
            points,
            ..Element::default()
        });
    }

    /// A box with an optional label.
    fn boxed(&mut self, kind: &str, rect: [f32; 4], label: Option<String>, style: Style) {
        self.child(kind, rect, label, style, Vec::new());
    }

    /// A line through local points, as a freehand or a line element.
    fn path(&mut self, kind: &str, points: &[Point], style: Style) {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in points {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let relative = points
            .iter()
            .map(|p| [p[0] - lo[0], p[1] - lo[1]])
            .collect();
        self.child(kind, [lo[0], lo[1], hi[0], hi[1]], None, style, relative);
    }
}

/// The estimated width of one line of text, in local units.
fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * GLYPH_EM
}

/// The box a line of text fills, for its background: its estimated width at the label's
/// alignment, and its line height, centred on `y`.
fn ink_box(rect: [f32; 4], width: f32, align_right: bool, y: f32, size: f32) -> [f32; 4] {
    let (left, right) = if align_right {
        (rect[2] - width, rect[2])
    } else {
        (rect[0], rect[0] + width)
    };
    let half = size * LINE_HEIGHT / 2.0;
    [left, y - half, right, y + half]
}

/// A background that covers text, padded a little, as `ink` says.
fn pad(ink: [f32; 4]) -> [f32; 4] {
    [
        ink[0] - BACKING_PAD_X,
        ink[1] - BACKING_PAD_Y,
        ink[2] + BACKING_PAD_X,
        ink[3] + BACKING_PAD_Y,
    ]
}

/// The fill of the lane band nearest an x position, the paper-safe fill when there are no lanes.
fn band_at(bands: &[Band], x: f32) -> &'static str {
    match bands.iter().position(|b| x < b.rect[2]) {
        Some(i) => bands[i].fill,
        None => bands.last().map_or(PAPER_BAND, |b| b.fill),
    }
}

/// A background for text: opaque, with rounded corners and no outline.
fn backing_style(fill: &str) -> Style {
    Style {
        corner_radius: BACKING_CORNER,
        ..fill_style(fill)
    }
}

fn fill_style(fill: &str) -> Style {
    Style {
        stroke: "transparent".into(),
        fill: fill.into(),
        stroke_width: 0.0,
        corner_radius: 0.0,
        ..Style::default()
    }
}

fn line_style(colour: &str, width: f32) -> Style {
    Style {
        stroke: colour.into(),
        fill: "transparent".into(),
        stroke_width: width,
        corner_radius: 0.0,
        ..Style::default()
    }
}

fn dot_style(colour: &str) -> Style {
    Style {
        stroke: colour.into(),
        fill: colour.into(),
        stroke_width: 1.0,
        corner_radius: 0.0,
        ..Style::default()
    }
}

/// The style of a text child. For text, the stroke is the ink, so it is `auto` (the theme's ink)
/// unless the child names its own colour.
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

/// The drawing for one laid out timeline. With a cut time, the parts after it are left out and
/// the tracks stop at a now line.
fn draw(parts: &mut Parts, lay: &Layout, until: Option<f32>) {
    let keep = |t: f32| until.is_none_or(|cut| t <= cut);
    let [left, top, right, _] = lay.plot;
    for band in &lay.bands {
        let [l, _, r, _] = band.rect;
        parts.boxed("rect", band.rect, None, fill_style(band.fill));
        parts.boxed("rect", pad(band.title_ink), None, backing_style(PAPER_BAND));
        parts.boxed(
            "text",
            [l, 0.0, r, top],
            Some(band.title.clone()),
            text_style(TITLE_TEXT, Align::Center, None),
        );
    }
    parts.path("line", &lay.axis, line_style(AXIS, 1.0));
    for tick in lay.ticks.iter().filter(|tick| keep(tick.t)) {
        parts.boxed(
            "text",
            [0.0, tick.y - 8.0, AXIS_X - 4.0, tick.y + 8.0],
            Some(tick.text.clone()),
            text_style(12.0, Align::Right, None),
        );
    }
    for run in &lay.runs {
        let points = match until {
            None => run.points.clone(),
            Some(cut) => cut_path(&run.points, lay.scale.y(cut), lay.scale.sign()),
        };
        if points.len() >= 2 {
            parts.path("freehand", &points, line_style(&run.colour, 3.0));
        }
    }
    for mark in lay.marks.iter().filter(|mark| keep(mark.t)) {
        let [x, y] = mark.at;
        if mark.bar {
            let bar = [[x - BAR, y], [x + BAR, y]];
            parts.path("line", &bar, line_style(&mark.colour, 3.0));
        } else {
            let rect = [x - DOT, y - DOT, x + DOT, y + DOT];
            parts.boxed("ellipse", rect, None, dot_style(&mark.colour));
        }
    }
    for label in lay.labels.iter().filter(|label| keep(label.t)) {
        let align = if label.align_right {
            Align::Right
        } else {
            Align::Left
        };
        let fill = band_at(&lay.bands, (label.ink[0] + label.ink[2]) / 2.0);
        parts.boxed("rect", pad(label.ink), None, backing_style(fill));
        let style = text_style(LABEL_TEXT, align, None);
        parts.boxed("text", label.rect, Some(label.text.clone()), style);
    }
    if let Some(cut) = until {
        let y = lay.scale.y(cut);
        let mut style = line_style(NOW, 1.5);
        style.dash = Dash::Dashed;
        parts.path("line", &[[left, y], [right, y]], style);
        // As tall as a line of its text, centred on y - 9, or the renderer draws nothing.
        let rect = [right - 160.0, y - 17.0, right - 4.0, y - 1.0];
        let text = format_time(cut);
        let ink = ink_box(
            rect,
            text_width(&text, LABEL_TEXT),
            true,
            y - 9.0,
            LABEL_TEXT,
        );
        let fill = band_at(&lay.bands, (ink[0] + ink[2]) / 2.0);
        parts.boxed("rect", pad(ink), None, backing_style(fill));
        parts.boxed(
            "text",
            rect,
            Some(text),
            text_style(12.0, Align::Right, Some(NOW)),
        );
    }
}

/// Shows why the source did not parse, in a red box the size of the element.
fn error_parts(parts: &mut Parts, w: f32, h: f32, message: &str) {
    parts.boxed("rect", [0.0, 0.0, w, h], None, line_style(NOW, 1.0));
    let text = format!("Timeline error: {message}");
    let rect = [12.0, 12.0, (w - 12.0).max(24.0), (h - 12.0).max(24.0)];
    parts.boxed(
        "text",
        rect,
        Some(text),
        text_style(14.0, Align::Left, Some(NOW)),
    );
}

/// Mixes two #rrggbb colours: `share` of the first, the rest of the second.
fn mix(a: &str, b: &str, share: f32) -> String {
    let channels = |c: &str| -> [f32; 3] {
        [1, 3, 5].map(|i| {
            c.get(i..i + 2)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                .unwrap_or(0) as f32
        })
    };
    let (x, y) = (channels(a), channels(b));
    let [r, g, bl] = [0, 1, 2].map(|k| (x[k] * share + y[k] * (1.0 - share)).round() as u8);
    format!("#{r:02x}{g:02x}{bl:02x}")
}

/// A colour moved toward white by `share`.
fn lighten(colour: &str, share: f32) -> String {
    mix("#ffffff", colour, share)
}

/// A hash of a track's id (FNV-1a), which gives each thread its own phase.
fn fnv(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// How far a thread sways sideways at a height. It is full strength away from bends and fades to
/// nothing at them, so curves still meet their dots.
fn wave_offset(id: &str, y: f32, bends: &[(f32, f32)]) -> f32 {
    let nearest = bends
        .iter()
        .map(|&(lo, hi)| {
            if y < lo {
                lo - y
            } else if y > hi {
                y - hi
            } else {
                0.0
            }
        })
        .fold(f32::INFINITY, f32::min);
    let weight = (nearest / WAVE_BLEND).min(1.0);
    let phase = (fnv(id) % 6283) as f32 / 1000.0;
    WAVE_AMPLITUDE * (std::f32::consts::TAU * y / WAVE_PERIOD + phase).sin() * weight
}

/// The parts of a polyline within the band from `lo` to `hi` in y, with each crossing put on the
/// edge of the band.
fn clip_y(points: &[Point], lo: f32, hi: f32) -> Vec<Point> {
    let inside = |p: &Point| p[1] >= lo && p[1] <= hi;
    let mut out = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        if i > 0 {
            let q = points[i - 1];
            if inside(&q) != inside(&p) {
                let edge = if q[1] < lo || p[1] < lo { lo } else { hi };
                let f = (edge - q[1]) / (p[1] - q[1]);
                out.push([q[0] + (p[0] - q[0]) * f, edge]);
            }
        }
        if inside(&p) {
            out.push(p);
        }
    }
    out
}

/// How far the whole drawing moves during a replay so that the present stays on its follow line.
/// Heads rise until they reach the line; after that the drawing scrolls behind them. Without a
/// time there is no scrolling.
fn follow(lay: &Layout, until: Option<f32>) -> f32 {
    let Some(cut) = until else { return 0.0 };
    let [_, top, _, bottom] = lay.plot;
    let sign = lay.scale.sign();
    let line = if sign < 0.0 {
        top + FOLLOW_SHARE * (bottom - top)
    } else {
        bottom - FOLLOW_SHARE * (bottom - top)
    };
    let head = lay.scale.y(cut);
    if (head - line) * sign > 0.0 {
        line - head
    } else {
        0.0
    }
}

/// Which tracks have ended by a time: a track ends when it merges or ends. Without a time, every
/// track that ends in the timeline has.
fn ended_by(tl: &Timeline, until: Option<f32>) -> Vec<bool> {
    let mut ended = vec![false; tl.tracks.len()];
    for event in &tl.events {
        if until.is_some_and(|cut| event.t > cut) {
            continue;
        }
        if let Action::End { track } | Action::Merge { track, .. } = event.action {
            ended[track] = true;
        }
    }
    ended
}

fn head_style(fill: &str, stroke: &str) -> Style {
    Style {
        stroke: stroke.into(),
        fill: fill.into(),
        stroke_width: 2.0,
        corner_radius: 0.0,
        ..Style::default()
    }
}

/// The threads style: each track a glowing thread rising through time on a night sky, with a
/// bright head at its tip and its name riding above the head. Every part is opaque.
fn draw_threads(parts: &mut Parts, tl: &Timeline, lay: &Layout, until: Option<f32>) {
    let (w, h) = (parts.owner.w, parts.owner.h);
    parts.boxed("rect", [0.0, 0.0, w, h], None, fill_style(BACKGROUND));
    let keep = |t: f32| until.is_none_or(|cut| t <= cut);
    let inside = |y: f32| (0.0..=h).contains(&y);
    let sign = lay.scale.sign();
    let shift = follow(lay, until);
    let ended = ended_by(tl, until);

    let axis: Vec<Point> = lay.axis.iter().map(|p| [p[0], p[1] + shift]).collect();
    let axis = clip_y(&axis, 0.0, h);
    if axis.len() >= 2 {
        parts.path("line", &axis, line_style(THREAD_AXIS, 1.0));
    }
    for tick in lay.ticks.iter().filter(|tick| keep(tick.t)) {
        let y = tick.y + shift;
        if inside(y) {
            // As tall as a line of its text, or the renderer draws nothing.
            let rect = [0.0, y - 8.0, AXIS_X - 4.0, y + 8.0];
            let style = text_style(11.0, Align::Right, Some(THREAD_TEXT));
            parts.boxed("text", rect, Some(tick.text.clone()), style);
        }
    }

    // Each thread, as far as it has got; its tip carries its head.
    let mut tips: Vec<Option<Point>> = vec![None; tl.tracks.len()];
    for run in &lay.runs {
        let id = tl.tracks[run.track].id.as_str();
        let bends = &lay.bends[run.track];
        let mut points: Vec<Point> = run
            .points
            .iter()
            .map(|&p| [p[0] + wave_offset(id, p[1], bends), p[1]])
            .collect();
        if let Some(cut) = until {
            points = cut_path(&points, lay.scale.y(cut), sign);
        }
        let points: Vec<Point> = points.into_iter().map(|p| [p[0], p[1] + shift]).collect();
        let Some(&tip) = points.last() else { continue };
        tips[run.track] = Some(tip);
        let visible = clip_y(&points, 0.0, h);
        if visible.len() >= 2 {
            let glow = mix(&run.colour, BACKGROUND, 0.25);
            parts.path("freehand", &visible, line_style(&glow, 8.0));
            parts.path(
                "freehand",
                &visible,
                line_style(&lighten(&run.colour, 0.15), 2.0),
            );
        }
    }

    for mark in lay.marks.iter().filter(|m| keep(m.t)) {
        let [x, y] = mark.at;
        let y = y + shift;
        if !inside(y) {
            continue;
        }
        let x = x + wave_offset(
            &tl.tracks[mark.track].id,
            mark.at[1],
            &lay.bends[mark.track],
        );
        if mark.bar {
            let bar = [[x - BAR, y], [x + BAR, y]];
            parts.path("line", &bar, line_style(&mark.colour, 3.0));
        } else {
            let rect = [
                x - DOT_THREADS,
                y - DOT_THREADS,
                x + DOT_THREADS,
                y + DOT_THREADS,
            ];
            parts.boxed("ellipse", rect, None, dot_style(&mark.colour));
        }
    }

    for label in lay.labels.iter().filter(|l| l.lead && keep(l.t)) {
        let [l, t, r, b] = label.rect;
        let y = (t + b) / 2.0 + shift;
        if inside(y) {
            let align = if label.align_right {
                Align::Right
            } else {
                Align::Left
            };
            let style = text_style(11.0, align, Some(THREAD_LABEL));
            parts.boxed(
                "text",
                [l, y - 9.0, r, y + 9.0],
                Some(label.text.clone()),
                style,
            );
        }
    }

    for (track, tip) in tips.iter().enumerate() {
        let Some([x, y]) = *tip else { continue };
        if !inside(y) {
            continue;
        }
        let colour = tl.tracks[track].colour.as_str();
        let head = if ended[track] {
            head_style(&mix(colour, BACKGROUND, 0.5), colour)
        } else {
            head_style("#ffffff", colour)
        };
        let rect = [
            x - HEAD_RADIUS,
            y - HEAD_RADIUS,
            x + HEAD_RADIUS,
            y + HEAD_RADIUS,
        ];
        parts.boxed("ellipse", rect, None, head);
        let name_y = y + sign * NAME_OFFSET;
        if inside(name_y) {
            let name = tl.tracks[track].label.clone();
            let width = (text_width(&name, NAME_TEXT) + 12.0).min(LABEL_WIDTH);
            let rect = [x - width / 2.0, name_y - 9.0, x + width / 2.0, name_y + 9.0];
            let style = text_style(NAME_TEXT, Align::Center, Some(&lighten(colour, 0.35)));
            parts.boxed("text", rect, Some(name), style);
        }
    }

    // Lanes the source declared are titled small along the bottom.
    if lay.lanes_declared {
        for band in &lay.bands {
            let [l, _, r, _] = band.rect;
            let rect = [l, h - FOOTER, r, h];
            let style = text_style(11.0, Align::Center, Some(THREAD_TEXT));
            parts.boxed("text", rect, Some(band.title.clone()), style);
        }
    }
}

/// The ordinary elements that draw a timeline element, in world coordinates.
///
/// With a cut time, the timeline is shown as it stands at that time. Its layout is still the full
/// one, so nothing moves while it replays, and the tracks stop at a now line.
pub fn expand(e: &Element, until: Option<f32>) -> Vec<Element> {
    let text = e.timeline.as_ref().map_or("", |t| t.text.as_str());
    let mut parts = Parts {
        owner: e,
        out: Vec::new(),
    };
    match parse(text) {
        Ok(tl) => {
            let lay = layout(&tl, e.w, e.h);
            match tl.look {
                Look::Chart => draw(&mut parts, &lay, until),
                Look::Threads => draw_threads(&mut parts, &tl, &lay, until),
            }
        }
        Err(message) => error_parts(&mut parts, e.w, e.h, &message),
    }
    parts.out
}

/// Where a timeline's clock runs, in world coordinates, and the times it covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub from: Point,
    pub to: Point,
    pub t_min: f32,
    pub t_max: f32,
    /// How many distinct times have events.
    pub times: usize,
}

/// The clock of a timeline element, or None when its source does not parse.
pub fn clock(e: &Element) -> Option<Clock> {
    let tl = parse(&e.timeline.as_ref()?.text).ok()?;
    let [a, b] = layout(&tl, e.w, e.h).span;
    let mut times: Vec<f32> = tl.events.iter().map(|ev| ev.t).collect();
    times.sort_by(f32::total_cmp);
    times.dedup();
    Some(Clock {
        from: [e.x + a[0], e.y + a[1]],
        to: [e.x + b[0], e.y + b[1]],
        t_min: tl.t_min,
        t_max: tl.t_max,
        times: times.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::TimelineData;

    fn source(text: &str) -> Element {
        let mut e = Element::new("timeline", 380.0, 260.0);
        e.timeline = Some(TimelineData {
            text: text.into(),
            until: None,
        });
        e
    }

    fn labels(children: &[Element]) -> Vec<&str> {
        children
            .iter()
            .filter(|c| c.kind == "text")
            .filter_map(|c| c.label.as_deref())
            .collect()
    }

    #[test]
    fn the_example_parses_into_sorted_events() {
        let tl = parse(EXAMPLE).expect("the example parses");
        assert_eq!(tl.lanes.len(), 3);
        assert_eq!(tl.tracks.len(), 2);
        assert_eq!(tl.tracks[0].colour, "#e03131");
        assert_eq!(tl.tracks[1].colour, "#1971c2");
        assert_eq!(tl.events.len(), 7);
        assert!(tl.events.windows(2).all(|w| w[0].t <= w[1].t));
        assert_eq!((tl.t_min, tl.t_max), (1990.0, 2025.0));
        assert_eq!(tl.direction, Direction::Up);
        assert_eq!(tl.events[3].label, "Ivo joins");
    }

    #[test]
    fn tracks_without_a_colour_take_the_palette_in_turn() {
        let tl = parse("lane a A\ntrack x X\ntrack y Y").expect("parses");
        assert_eq!(tl.tracks[0].colour, PALETTE[0]);
        assert_eq!(tl.tracks[1].colour, PALETTE[1]);
    }

    #[test]
    fn every_error_names_its_line() {
        let cases = [
            (
                "lane a A\ntrack x X\n1990 start y a",
                "line 3: track y is not declared",
            ),
            (
                "lane a A\ntrack x X\n1990 start x zz",
                "line 3: lane zz is not declared",
            ),
            (
                "lane a A\ntrack x X\n1990 event x",
                "line 3: track x has not started",
            ),
            (
                "lane a A\ntrack x X\n1990 start x a\n1991 start x a",
                "line 4: track x has already started",
            ),
            (
                "lane a A\ntrack x X\n1990 start x a\n1991 end x\n1992 event x",
                "line 5: track x has ended",
            ),
            (
                "lane a A\ntrack x X\n1990 start x a\n1995 merge x x",
                "line 4: track x cannot merge into itself",
            ),
            (
                "lane a A\ntrack x X\ntrack y Y\n1990 start x a\n1991 merge x y",
                "line 5: track y has not started",
            ),
            (
                "lane a A\ntrack x X\n1990 start x a\n1995 split x x a",
                "line 4: track x has already started",
            ),
            (
                "lane a A\ntrack x X\n1990 jump x",
                "line 3: unknown keyword 'jump'",
            ),
            (
                "lane a A\ntrack x X\nsoon start x a",
                "line 3: unknown keyword 'soon'",
            ),
            ("lane a A\nfoo", "line 2: unknown keyword 'foo'"),
            (
                "lane a A\ntrack x X\n1990",
                "line 3: missing action after the time",
            ),
            (
                "lane a A\ntrack x X\n1990 start x",
                "line 3: start needs a lane",
            ),
            ("direction sideways", "line 1: direction must be up or down"),
            ("lane a A\nlane a B", "line 2: lane a is already declared"),
            ("track a #zzz A", "line 1: colour must look like #rrggbb"),
        ];
        for (text, message) in cases {
            assert_eq!(parse(text).expect_err(text), message, "{text}");
        }
    }

    #[test]
    fn limits_are_enforced_with_the_line_that_breaks_them() {
        let mut lanes = String::new();
        for i in 0..31 {
            lanes.push_str(&format!("lane l{i} L{i}\n"));
        }
        assert_eq!(
            parse(&lanes).expect_err("lanes"),
            "line 31: more than 30 lanes"
        );

        let mut events = String::from("lane a A\ntrack x X\n1 start x a\n");
        for i in 0..1000 {
            events.push_str(&format!("{} event x\n", i + 2));
        }
        assert_eq!(
            parse(&events).expect_err("events"),
            "line 1003: more than 1000 events"
        );
    }

    #[test]
    fn comments_blank_lines_and_unsorted_events_are_read() {
        let text = "// a note\n\ntimeline\nlane a A\n\ntrack x X\n2000 event x later\n// between\n1990 start x a first\n";
        let tl = parse(text).expect("parses");
        assert_eq!(tl.events[0].label, "first");
        assert_eq!(tl.events[0].t, 1990.0);
        assert_eq!(tl.events[1].label, "later");
    }

    #[test]
    fn split_takes_a_lane_token_only_when_it_names_a_lane() {
        let text = "lane a A\nlane b B\ntrack x X\ntrack y Y\ntrack z Z\n1990 start x a\n1995 split x y b Breaks off\n1996 split x z Ivo joins\n";
        let tl = parse(text).expect("parses");
        assert_eq!(
            tl.events[1].action,
            Action::Split {
                track: 0,
                new: 1,
                lane: Some(1)
            }
        );
        assert_eq!(tl.events[1].label, "Breaks off");
        assert_eq!(
            tl.events[2].action,
            Action::Split {
                track: 0,
                new: 2,
                lane: None
            }
        );
        assert_eq!(tl.events[2].label, "Ivo joins");
    }

    #[test]
    fn a_track_keeps_its_x_while_it_stays_in_one_lane() {
        let tl =
            parse("lane a A\ntrack x X\n1990 start x a\n2000 event x\n2010 event x\n2020 end x")
                .expect("parses");
        let lay = layout(&tl, 760.0, 520.0);
        let x = lay.marks[0].at[0];
        assert_eq!(lay.marks.len(), 4);
        assert!(lay.marks.iter().all(|m| (m.at[0] - x).abs() < 1e-3));
        assert!(lay.runs[0].points.iter().all(|p| (p[0] - x).abs() < 1e-3));
    }

    #[test]
    fn up_puts_the_earliest_time_lowest_and_down_reverses_it() {
        let text = "lane a A\ntrack x X\n1990 start x a\n2000 event x";
        let up = layout(&parse(text).expect("parses"), 760.0, 520.0);
        assert!(up.scale.y(1990.0) > up.scale.y(2000.0));
        let down_text = format!("direction down\n{text}");
        let down = layout(&parse(&down_text).expect("parses"), 760.0, 520.0);
        assert!(down.scale.y(1990.0) < down.scale.y(2000.0));
    }

    #[test]
    fn a_single_time_still_has_a_place_on_the_page() {
        let tl = parse("lane a A\ntrack x X\n1990 start x a").expect("parses");
        let lay = layout(&tl, 760.0, 520.0);
        assert!(lay.scale.y(1990.0).is_finite());
        assert!(lay.marks[0].at[1] >= 0.0 && lay.marks[0].at[1] <= 520.0);
    }

    #[test]
    fn everything_drawn_lies_inside_the_box() {
        let e = source(EXAMPLE);
        for child in expand(&e, None) {
            let (left, top) = (child.x - e.x, child.y - e.y);
            assert!(
                left >= -0.5
                    && top >= -0.5
                    && left + child.w <= e.w + 0.5
                    && top + child.h <= e.h + 0.5,
                "{} lies outside the box at {:?}",
                child.id,
                (left, top, child.w, child.h)
            );
        }
    }

    #[test]
    fn the_example_expands_to_its_dots_bars_and_labels() {
        let e = source(EXAMPLE);
        let children = expand(&e, None);
        let dots = children.iter().filter(|c| c.kind == "ellipse").count();
        let bars = children
            .iter()
            .filter(|c| c.kind == "line" && (c.w - 14.0).abs() < 0.01)
            .count();
        assert_eq!(dots, 6);
        assert_eq!(bars, 1);
        let texts = labels(&children);
        for word in [
            "Home",
            "School",
            "Work",
            "Born",
            "School",
            "First job",
            "Ivo joins",
            "Leaves",
            "Retires",
            "Promotion",
        ] {
            assert!(texts.contains(&word), "missing {word}");
        }
        let mut ids: Vec<&str> = children.iter().map(|c| c.id.as_str()).collect();
        assert!(
            ids.iter()
                .all(|id| id.starts_with(&format!("{}::tl", e.id)))
        );
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), children.len());
    }

    #[test]
    fn a_replay_cut_hides_the_future_and_stops_the_lines_at_the_now_line() {
        let e = source(EXAMPLE);
        let cut = 2010.0;
        let lay = layout(&parse(EXAMPLE).expect("parses"), e.w, e.h);
        let now = e.y + lay.scale.y(cut);
        let children = expand(&e, Some(cut));
        let texts = labels(&children);
        assert!(texts.contains(&"Born"));
        assert!(!texts.contains(&"Leaves"));
        assert!(!texts.contains(&"Retires"));
        assert!(!texts.contains(&"Promotion"));
        let lines: Vec<&Element> = children.iter().filter(|c| c.kind == "freehand").collect();
        assert!(!lines.is_empty());
        for line in lines {
            for p in &line.points {
                let y = line.y + p[1];
                assert!(
                    (y - now) * lay.scale.sign() <= 0.01,
                    "{y} is beyond the now line {now}"
                );
            }
        }
        assert!(
            children
                .iter()
                .any(|c| c.kind == "line" && c.style.dash == Dash::Dashed)
        );
    }

    #[test]
    fn a_bad_source_draws_its_error_inside_the_box() {
        let children = expand(&source("lane a A\nfoo"), None);
        assert!(
            children.iter().any(
                |c| c.label.as_deref() == Some("Timeline error: line 2: unknown keyword 'foo'")
            )
        );
    }

    #[test]
    fn times_read_as_whole_numbers_or_two_places() {
        assert_eq!(format_time(1990.0), "1990");
        assert_eq!(format_time(2.25), "2.25");
        assert_eq!(format_time(2.1), "2.1");
        assert_eq!(format_time(0.0), "0");
    }

    #[test]
    fn the_clock_runs_the_axis_from_the_earliest_to_the_latest_time() {
        let e = source(EXAMPLE);
        let clock = clock(&e).expect("the example has a clock");
        assert_eq!((clock.t_min, clock.t_max, clock.times), (1990.0, 2025.0, 7));
        assert!(clock.from[1] > clock.to[1]);
        assert_eq!(clock.from[0], e.x + AXIS_X);
    }
}

#[cfg(test)]
mod curve_tests {
    use super::*;
    use crate::scene::TimelineData;

    fn source(text: &str) -> Element {
        let mut e = Element::new("timeline", 380.0, 260.0);
        e.timeline = Some(TimelineData {
            text: text.into(),
            until: None,
        });
        e
    }

    fn mark_at(lay: &Layout, t: f32) -> Mark {
        lay.marks
            .iter()
            .find(|m| m.t == t)
            .cloned()
            .expect("a mark at that time")
    }

    fn line_of(lay: &Layout, track: usize) -> Vec<Point> {
        lay.runs
            .iter()
            .find(|r| r.track == track)
            .map(|r| r.points.clone())
            .expect("a line for that track")
    }

    /// Where a line leaves the lane at \`from_x\` (its last point there) and where it reaches \`to_x\`.
    fn curve_ends(points: &[Point], from_x: f32, to_x: f32) -> (Point, Point) {
        let near = |p: &Point, x: f32| (p[0] - x).abs() < 1e-3;
        let from = *points
            .iter()
            .rev()
            .find(|p| near(p, from_x))
            .expect("leaves its lane");
        let to = *points
            .iter()
            .find(|p| near(p, to_x))
            .expect("reaches its lane");
        (from, to)
    }

    /// The height a curve takes for a gap, by the rule: 60% of the gap, within 24 and 120, and
    /// never more than 90% of the gap.
    fn expected_height(gap: f32) -> f32 {
        (0.6 * gap).clamp(24.0, 120.0).min(0.9 * gap)
    }

    /// The height of the one move in a two-lane timeline, whose first and last events are its
    /// neighbours in time.
    fn move_height(lay: &Layout) -> f32 {
        let old_x = mark_at(lay, lay.marks[0].t).at[0];
        let new_x = lay.marks.last().expect("a mark").at[0];
        let (from, to) = curve_ends(&line_of(lay, 0), old_x, new_x);
        (to[1] - from[1]).abs()
    }

    #[test]
    fn a_move_arrives_in_its_lane_at_its_time_and_leaves_its_old_lane_a_height_in_the_past() {
        for (direction, sign) in [("", -1.0), ("direction down\n", 1.0)] {
            let text = format!(
                "{direction}lane a A\nlane b B\ntrack x X\n1990 start x a\n2000 move x b\n2025 event x"
            );
            let lay = layout(&parse(&text).expect("parses"), 760.0, 520.0);
            let y = lay.scale.y(2000.0);
            let old_x = mark_at(&lay, 1990.0).at[0];
            let new_x = mark_at(&lay, 2025.0).at[0];
            assert_eq!(
                mark_at(&lay, 2000.0).at,
                [new_x, y],
                "the dot is in the new lane"
            );
            let (from, to) = curve_ends(&line_of(&lay, 0), old_x, new_x);
            assert_eq!(to, [new_x, y]);
            let gap = (y - lay.scale.y(1990.0)).abs();
            let height = sign * (y - from[1]);
            assert!(
                (height - expected_height(gap)).abs() < 1e-3,
                "{height} for a gap of {gap}"
            );
            assert!((from[1] - (y - sign * height)).abs() < 1e-3, "{from:?}");
        }
    }

    #[test]
    fn a_transition_is_never_taller_than_nine_tenths_of_its_gap_nor_than_120() {
        // The move from 2 to 100 is the only transition, and its gap is the distance from 1 to 2.
        let short = layout(
            &parse(
                "lane a A
lane b B
track x X
1 start x a
2 move x b
100 event x",
            )
            .expect("parses"),
            760.0,
            520.0,
        );
        let gap = (short.scale.y(1.0) - short.scale.y(2.0)).abs();
        let height = move_height(&short);
        assert!(
            (height - 0.9 * gap).abs() < 1e-3,
            "{height} for a gap of {gap}"
        );
        let long = layout(
            &parse(
                "lane a A
lane b B
track x X
0 start x a
50 move x b
100 event x",
            )
            .expect("parses"),
            760.0,
            520.0,
        );
        assert_eq!(move_height(&long), 120.0);
    }

    #[test]
    fn a_split_leaves_the_parent_at_the_event_and_reaches_its_lane_a_height_in_the_future() {
        let text = "lane a A\nlane b B\ntrack x X\ntrack y Y\n1990 start x a\n2000 split x y b Breaks off\n2025 event y";
        let lay = layout(&parse(text).expect("parses"), 760.0, 520.0);
        let s = lay.scale.sign();
        let y = lay.scale.y(2000.0);
        let parent_x = mark_at(&lay, 1990.0).at[0];
        let new_x = mark_at(&lay, 2025.0).at[0];
        assert_eq!(mark_at(&lay, 2000.0).at, [parent_x, y]);
        let line = line_of(&lay, 1);
        assert_eq!(line[0], [parent_x, y]);
        let (_, to) = curve_ends(&line, parent_x, new_x);
        let gap = (lay.scale.y(2025.0) - y).abs();
        let height = (to[1] - y) * s;
        assert!(
            (height - expected_height(gap)).abs() < 1e-3,
            "{height} for a gap of {gap}"
        );
        assert!((to[1] - (y + s * height)).abs() < 1e-3, "{to:?}");
    }

    #[test]
    fn a_merge_leaves_its_lane_a_height_in_the_past_and_arrives_at_the_target_at_the_event() {
        let text = "lane a A\nlane b B\ntrack x X\ntrack y Y\n1990 start x a\n1995 start y b\n2000 merge x y\n2025 event y";
        let lay = layout(&parse(text).expect("parses"), 760.0, 520.0);
        let y = lay.scale.y(2000.0);
        let x_a = mark_at(&lay, 1990.0).at[0];
        let target = mark_at(&lay, 1995.0).at[0];
        assert_eq!(mark_at(&lay, 2000.0).at, [target, y]);
        let (from, to) = curve_ends(&line_of(&lay, 0), x_a, target);
        assert_eq!(to, [target, y]);
        let gap = (y - lay.scale.y(1990.0)).abs();
        let height = lay.scale.sign() * (y - from[1]);
        assert!(
            (height - expected_height(gap)).abs() < 1e-3,
            "{height} for a gap of {gap}"
        );
    }

    #[test]
    fn a_move_then_a_merge_on_one_track_never_goes_back_in_time() {
        for (direction, sign) in [("", -1.0), ("direction down\n", 1.0)] {
            // Mia moves at 2014 and merges into Ivo at 2016: two transitions two years apart.
            let text = format!(
                "{direction}lane a A\nlane b B\ntrack x X\ntrack y Y\n1990 start y b\n2001 start x a\n2014 move x b\n2016 merge x y\n2025 event y"
            );
            let lay = layout(&parse(&text).expect("parses"), 760.0, 520.0);
            let line = line_of(&lay, 0);
            for pair in line.windows(2) {
                assert!(
                    (pair[1][1] - pair[0][1]) * sign >= -1e-3,
                    "{:?} then {:?} goes back in time",
                    pair[0],
                    pair[1]
                );
            }
            // The line reaches the height the move arrives at, before the merge begins.
            let arrived = lay.scale.y(2014.0);
            assert!(
                line.iter().any(|p| (p[1] - arrived).abs() < 1e-3),
                "{arrived}"
            );
        }
    }

    #[test]
    fn a_move_at_the_last_time_stays_inside_the_box() {
        let text = "lane a A\nlane b B\ntrack x X\n1990 start x a\n2000 move x b";
        let lay = layout(&parse(text).expect("parses"), 760.0, 520.0);
        for point in line_of(&lay, 0) {
            assert!(point[1] >= 0.0 && point[1] <= 520.0, "{point:?}");
        }
    }

    /// Every piece of text that is a label (not a number on the axis) is preceded by its background,
    /// which is opaque and takes the fill of the lane band it sits in.
    #[test]
    fn every_label_has_an_opaque_background_just_behind_it_in_its_lane_band() {
        for until in [None, Some(2010.0)] {
            let children = expand(&source(EXAMPLE), until);
            assert!(children.iter().all(|c| c.style.opacity == 1.0));
            let mut labels = 0;
            for (i, child) in children.iter().enumerate() {
                let text = child.label.as_deref().unwrap_or("");
                if child.kind != "text"
                    || text.parse::<f32>().is_ok()
                    || child.style.text_color.is_some()
                {
                    continue;
                }
                labels += 1;
                let backing = &children[i - 1];
                assert_eq!(backing.kind, "rect", "{text} has no background");
                assert_eq!(backing.style.corner_radius, 3.0);
                assert!(
                    ["#f1f3f5", "#f8f9fa"].contains(&backing.style.fill.as_str()),
                    "{text} background is {}",
                    backing.style.fill
                );
            }
            assert!(labels > 0);
        }
        let children = expand(&source(EXAMPLE), None);
        let born = children
            .iter()
            .position(|c| c.label.as_deref() == Some("Born"))
            .expect("Born");
        assert_eq!(
            children[born - 1].style.fill,
            "#f1f3f5",
            "Born sits in the Home lane"
        );
        // A cut that hides a label hides its background with it.
        let cut = expand(&source(EXAMPLE), Some(2010.0));
        assert!(!cut.iter().any(|c| c.label.as_deref() == Some("Leaves")));
        assert_eq!(
            cut.iter()
                .filter(|c| c.label.as_deref() == Some("Born"))
                .count(),
            1
        );
    }
}

#[cfg(test)]
mod threads_tests {
    use super::*;
    use crate::scene::TimelineData;

    /// The example in the documentation.
    const THREADS: &str = "timeline
style threads
track grandma #8ea2ff Grandma
track mom #ff7aa8 Mom
track me #d4ff5e Me
track dad #7ab8ff Dad
track grandpa #e6e9f2 Grandpa
0 start grandma
0 start mom
0 start dad
0 start grandpa
30 start me Born
62 end grandpa
71 end grandma
80 event mom Retires
";

    /// A threads element at its short size.
    fn threads_at(text: &str, until: Option<f32>) -> (Element, Vec<Element>) {
        let mut e = Element::new("timeline", 0.0, 0.0);
        (e.x, e.y, e.w, e.h) = (0.0, 0.0, 540.0, 960.0);
        e.timeline = Some(TimelineData {
            text: text.into(),
            until,
        });
        let children = expand(&e, until);
        (e, children)
    }

    fn heads(children: &[Element]) -> Vec<&Element> {
        children
            .iter()
            .filter(|c| c.kind == "ellipse" && (c.w - 10.0).abs() < 1e-3)
            .collect()
    }

    fn centre(e: &Element) -> Point {
        [e.x + e.w / 2.0, e.y + e.h / 2.0]
    }

    #[test]
    fn the_style_is_chart_by_default_and_threads_when_asked() {
        assert_eq!(parse(EXAMPLE).expect("parses").look, Look::Chart);
        assert_eq!(parse(THREADS).expect("parses").look, Look::Threads);
        assert_eq!(
            parse("style sideways").expect_err("refused"),
            "line 1: style must be chart or threads"
        );
    }

    #[test]
    fn threads_starts_need_no_lane_and_each_track_gets_a_column() {
        let tl = parse("style threads\ntrack a A\ntrack b B\n0 start a\n5 start b Born")
            .expect("parses");
        assert!(!tl.lanes_declared);
        assert_eq!(tl.lanes.len(), 2);
        assert_eq!(tl.events[0].action, Action::Start { track: 0, lane: 0 });
        assert_eq!(tl.events[1].action, Action::Start { track: 1, lane: 1 });
        assert_eq!(tl.events[1].label, "Born");
    }

    #[test]
    fn chart_starts_still_need_a_lane() {
        assert_eq!(
            parse("track a A\n0 start a").expect_err("refused"),
            "line 2: start needs a lane"
        );
        assert_eq!(
            parse("style threads\nlane a A\ntrack x X\n0 start x").expect_err("refused"),
            "line 4: start needs a lane"
        );
    }

    #[test]
    fn colours_mix_and_lighten() {
        assert_eq!(mix("#ff0000", "#000000", 0.5), "#800000");
        assert_eq!(lighten("#000000", 1.0), "#ffffff");
        assert_eq!(lighten("#102030", 0.0), "#102030");
    }

    #[test]
    fn the_waves_fade_to_nothing_at_a_bend() {
        assert_eq!(wave_offset("me", 150.0, &[(100.0, 150.0)]), 0.0);
        assert_eq!(wave_offset("me", 100.0, &[(100.0, 150.0)]), 0.0);
    }

    #[test]
    fn a_threads_timeline_has_a_night_background_and_opaque_parts() {
        let (_, children) = threads_at(THREADS, None);
        let first = &children[0];
        assert_eq!(
            (first.kind.as_str(), first.style.fill.as_str()),
            ("rect", "#0b1020")
        );
        assert_eq!((first.w, first.h), (540.0, 960.0));
        assert!(children.iter().all(|c| c.style.opacity == 1.0));
        let threads = children.iter().filter(|c| c.kind == "freehand").count();
        assert_eq!(threads, 2 * 5, "an underlay and a thread per track");
    }

    #[test]
    fn every_track_has_one_head_with_its_name_above_it() {
        let (_, children) = threads_at(THREADS, None);
        assert_eq!(heads(&children).len(), 5);
        for name in ["Grandma", "Mom", "Me", "Dad", "Grandpa"] {
            let label = children
                .iter()
                .find(|c| c.label.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("{name} is not drawn"));
            let [nx, ny] = centre(label);
            let head = heads(&children)
                .into_iter()
                .find(|h| (centre(h)[0] - nx).abs() < 1e-3)
                .unwrap_or_else(|| panic!("{name} has no head"));
            assert!(
                (ny - (centre(head)[1] - NAME_OFFSET)).abs() < 1e-3,
                "{name} is not above its head"
            );
        }
    }

    #[test]
    fn the_ended_heads_are_dim_and_the_others_are_white() {
        let (_, children) = threads_at(THREADS, None);
        let dim = heads(&children)
            .iter()
            .filter(|h| h.style.fill != "#ffffff")
            .count();
        assert_eq!(dim, 2, "grandpa and grandma have ended");
    }

    #[test]
    fn a_replay_puts_each_head_at_its_track_tip_and_names_only_started_tracks() {
        let (_, early) = threads_at(THREADS, Some(10.0));
        assert_eq!(heads(&early).len(), 4, "me has not started");
        assert!(!early.iter().any(|c| c.label.as_deref() == Some("Me")));
        let (e, _) = threads_at(THREADS, Some(10.0));
        let lay = layout(&parse(THREADS).expect("parses"), e.w, e.h);
        // Early on the present is below the follow line, so the heads rise without scrolling.
        for head in heads(&early) {
            assert!(
                (centre(head)[1] - lay.scale.y(10.0)).abs() < 1e-2,
                "{:?}",
                centre(head)
            );
        }
    }

    #[test]
    fn once_the_present_passes_the_follow_line_the_drawing_scrolls_so_it_stays_there() {
        let (e, children) = threads_at(THREADS, Some(60.0));
        let lay = layout(&parse(THREADS).expect("parses"), e.w, e.h);
        let [_, top, _, bottom] = lay.plot;
        let line = top + FOLLOW_SHARE * (bottom - top);
        let heads = heads(&children);
        assert_eq!(heads.len(), 5);
        for head in heads {
            assert!(
                (centre(head)[1] - line).abs() < 1e-2,
                "{:?} is not on {line}",
                centre(head)
            );
        }
    }

    #[test]
    fn nothing_threads_draws_lies_outside_the_box() {
        for until in [None, Some(10.0), Some(60.0), Some(79.0)] {
            let (e, children) = threads_at(THREADS, until);
            for child in children.iter().skip(1) {
                let (left, top) = (child.x - e.x, child.y - e.y);
                assert!(
                    left >= -0.5
                        && top >= -0.5
                        && left + child.w <= e.w + 0.5
                        && top + child.h <= e.h + 0.5,
                    "{} at {until:?} lies outside: {:?}",
                    child.id,
                    (left, top, child.w, child.h)
                );
            }
        }
    }

    #[test]
    fn a_chart_timeline_draws_as_before() {
        let mut e = Element::new("timeline", 380.0, 260.0);
        e.timeline = Some(TimelineData {
            text: EXAMPLE.into(),
            until: None,
        });
        let children = expand(&e, None);
        assert!(
            children
                .iter()
                .all(|c| c.kind != "ellipse" || (c.w - 6.0 * 2.0).abs() < 1e-3)
        );
        assert_eq!(children.iter().filter(|c| c.kind == "ellipse").count(), 6);
    }
}

#[cfg(test)]
mod text_box_tests {
    use super::*;
    use crate::scene::TimelineData;

    /// Text is drawn only in a box at least one line tall (see \`render::text::place\`), so every text
    /// child of a timeline must be, or it silently disappears.
    #[test]
    fn every_text_child_is_tall_enough_to_draw_a_line() {
        let threads = "timeline\nstyle threads\ntrack a A\ntrack b B\n0 start a\n30 start b\n62 end a\n80 event b Retires\n";
        for (text, w, h) in [(EXAMPLE, 760.0, 520.0), (threads, 540.0, 960.0)] {
            for until in [None, Some(40.0)] {
                let mut e = Element::new("timeline", 0.0, 0.0);
                (e.x, e.y, e.w, e.h) = (0.0, 0.0, w, h);
                e.timeline = Some(TimelineData {
                    text: text.into(),
                    until,
                });
                for child in expand(&e, until).iter().filter(|c| c.kind == "text") {
                    let size = child.style.font_size.unwrap_or(14.0);
                    assert!(
                        child.h >= size * 1.3 - 1e-3,
                        "{:?} at size {size} is {} tall",
                        child.label,
                        child.h
                    );
                }
            }
        }
    }
}
