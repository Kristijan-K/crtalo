//! The timeline element: lanes, tracks and events over time, written as plain text.
//!
//! The source is parsed once and laid out as ordinary elements in world coordinates, so render,
//! export and replay share their drawing code with every other kind. Timelines ignore rotation.
use crate::geometry::Point;
use crate::scene::{Align, Anchor, Dash, Document, Element, Style};
use std::collections::{BTreeSet, HashMap, HashSet};

pub const MAX_LANES: usize = 30;
pub const MAX_TRACKS: usize = 100;
pub const MAX_EVENTS: usize = 1_000;
pub const MAX_CHARS: usize = 100_000;
const MAX_LABEL: usize = 120;
/// The longest id a milestone can have.
const MAX_ID: usize = 40;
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
/// The threads style keeps its curves shorter, so a move shows close to its time.
const THREAD_MIN_SHIFT: f32 = 12.0;
const THREAD_MAX_SHIFT: f32 = 40.0;
/// How far a walking track sits beside the track it walks with, in local units.
const JOIN_GAP: f32 = 7.0;
/// Two heads closer than this, both walking together, share one name.
const JOINT_NEAR: f32 = 10.0;
/// A name that clashes with another moves up by one row of this height, at most NAME_ROWS times.
const NAME_ROW: f32 = 14.0;
const NAME_ROWS: usize = 4;
/// The threads style leaves this much room above its plot, so that names can rise toward the future
/// edge: the last heads sit at that edge, and four rows of names fit above them.
const THREAD_NAME_ROOM: f32 = 56.0;
/// The room kept sideways between two names before they count as clashing.
const NAME_PAD: f32 = 4.0;
/// How many passes follow the walks. Each pass copies the partners' lines the pass before drew.
const WALK_PASSES: usize = 3;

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
/// Milestones: a chart diamond's half-width and white outline, a threads diamond's half-width, the
/// colour and width of a drawing-wide line in the chart, and the threads style's line and label colours.
const DIAMOND: f32 = 8.0;
const DIAMOND_OUTLINE: f32 = 2.0;
const DIAMOND_THREADS: f32 = 6.0;
const WIDE_COLOUR: &str = "#868e96";
const WIDE_LINE: f32 = 1.5;
const WIDE_THREADS_LINE: f32 = 1.0;
const MARK_LABEL: &str = "#e6e9f2";
const MARK_TEXT: f32 = 12.0;
/// A drawing-wide milestone's label sits this far above its line, centred.
const WIDE_LABEL_RISE: f32 = 11.0;
/// A chart milestone's label box is this tall. Its text is TITLE_TEXT, which needs more than a
/// label's 18 units, or the renderer draws nothing.
const MILESTONE_BOX: f32 = 22.0;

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
    /// The track walks beside the other one from now on, JOIN_GAP to one side of it.
    Join {
        track: usize,
        with: usize,
    },
    /// The track stops walking and goes its own way: to its own slot in the lane that the other
    /// track is in, or to the given lane. The parser fills in the other track from the walk it ends.
    Leave {
        track: usize,
        with: usize,
        lane: Option<usize>,
    },
    End {
        track: usize,
    },
    /// A milestone: a diamond on its track, or a line across the whole plot when there is no track.
    Milestone {
        track: Option<usize>,
    },
}

impl Action {
    /// The track an event is about: the one that moves, splits, merges, joins, leaves or ends, or
    /// the one that starts or is seen. A milestone that spans every lane has none.
    fn track(&self) -> Option<usize> {
        match *self {
            Action::Start { track, .. }
            | Action::Event { track }
            | Action::Move { track, .. }
            | Action::Split { track, .. }
            | Action::Merge { track, .. }
            | Action::Join { track, .. }
            | Action::Leave { track, .. }
            | Action::End { track } => Some(track),
            Action::Milestone { track } => track,
        }
    }
}

/// One line of the source, once its names are resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// When the event happens. For a range this is its end.
    pub t: f32,
    /// Where a range starts. A move, join, leave or merge curves from here to t.
    pub from: Option<f32>,
    pub action: Action,
    pub label: String,
    /// A milestone's id: the one written after '@', or the one the parser gives it. None otherwise.
    pub id: Option<String>,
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
    Join,
    Leave,
    Milestone,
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
            "join" => Verb::Join,
            "leave" => Verb::Leave,
            "milestone" => Verb::Milestone,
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
            Verb::Join => "join",
            Verb::Leave => "leave",
            Verb::Milestone => "milestone",
        }
    }

    /// Whether the verb may take a range of times rather than a single time.
    fn takes_range(self) -> bool {
        matches!(self, Verb::Move | Verb::Merge | Verb::Join | Verb::Leave)
    }
}

/// An event line as read, before its names are looked up.
struct Step {
    t: f32,
    from: Option<f32>,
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

/// Reads the time at the start of an event line: one time, or a range t1-t2 that the event spans.
/// A '-' after the first character starts a range, so "-5" is a negative time and "-10--5" runs
/// from -10 to -5. Returns the start of the range, if there is one, and the time of the event.
fn read_time(line: usize, word: &str) -> Result<(Option<f32>, f32), String> {
    let split = word
        .char_indices()
        .skip(1)
        .find(|&(_, c)| c == '-')
        .map(|(i, _)| i);
    let Some(i) = split else {
        return Ok((None, single_time(line, word)?));
    };
    let from = range_time(line, &word[..i])?;
    let to = range_time(line, &word[i + 1..])?;
    if from >= to {
        return Err(format!("line {line}: a range must go forward in time"));
    }
    Ok((Some(from), to))
}

/// One time, which must be a finite number.
fn single_time(line: usize, word: &str) -> Result<f32, String> {
    let t: f64 = word
        .parse()
        .map_err(|_| format!("line {line}: unknown keyword '{word}'"))?;
    let t = t as f32;
    if t.is_finite() {
        Ok(t)
    } else {
        Err(format!("line {line}: time must be a finite number"))
    }
}

/// One end of a range, which must be a finite number.
fn range_time(line: usize, word: &str) -> Result<f32, String> {
    match word.parse::<f64>() {
        Ok(t) if (t as f32).is_finite() => Ok(t as f32),
        _ => Err(format!(
            "line {line}: a range needs two finite times, such as 16-18"
        )),
    }
}

/// Takes the next word of the rest of a line, or says what was missing.
fn take<'a>(rest: &mut &'a str, line: usize, verb: &str, what: &str) -> Result<&'a str, String> {
    let (word, after) = split_word(rest);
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

/// Takes an optional '@id' from the front of a milestone's text. The id must be a valid id.
fn take_mark_id(line: usize, rest: &mut &str) -> Result<Option<String>, String> {
    let (word, after) = split_word(rest);
    let Some(id) = word.strip_prefix('@') else {
        return Ok(None);
    };
    check_id(line, "milestone", id)?;
    *rest = after;
    Ok(Some(id.to_owned()))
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
        let (from, t) = read_time(line, word)?;
        let (verb, args) = split_word(rest);
        if verb.is_empty() {
            return Err(format!("line {line}: missing action after the time"));
        }
        let Some(verb) = Verb::parse(verb) else {
            return Err(format!("line {line}: unknown keyword '{verb}'"));
        };
        if from.is_some() && !verb.takes_range() {
            return Err(format!(
                "line {line}: only move, join, leave and merge take a time range"
            ));
        }
        if self.steps.len() >= MAX_EVENTS {
            return Err(format!("line {line}: more than {MAX_EVENTS} events"));
        }
        self.steps.push(Step {
            t,
            from,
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
        let mut id: Option<String> = None;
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
            Verb::Milestone => {
                let track = match take(&mut rest, line, verb, "track or *")? {
                    "*" => None,
                    name => Some(self.track_ref(line, name)?),
                };
                id = take_mark_id(line, &mut rest)?;
                Action::Milestone { track }
            }
            Verb::End => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                Action::End { track }
            }
            Verb::Join => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                let with =
                    self.track_ref(line, take(&mut rest, line, verb, "track to walk with")?)?;
                Action::Join { track, with }
            }
            Verb::Leave => {
                let track = self.track_ref(line, take(&mut rest, line, verb, "track")?)?;
                // A lane id after the track sends it to that lane; anything else is the label.
                let (word, after) = split_word(rest);
                let lane = self.lane_ids.get(word).copied();
                if lane.is_some() {
                    rest = after;
                }
                Action::Leave {
                    track,
                    with: track,
                    lane,
                }
            }
        };
        Ok(Event {
            t: step.t,
            from: step.from,
            action,
            label: label_or(line, rest, "")?,
            id,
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
        check_order(&mut events, &self.tracks)?;
        name_milestones(&mut events)?;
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

/// Checks each event against the state its track is in, in time order. A track may walk with one
/// other track at a time, and a track that someone walks with may not walk with anyone. A leave
/// learns here whom its track was walking with. Moving, splitting, merging or ending ends a walk.
fn check_order(events: &mut [(usize, Event)], tracks: &[Track]) -> Result<(), String> {
    let mut state = vec![State::Waiting; tracks.len()];
    let mut walking: Vec<Option<usize>> = vec![None; tracks.len()];
    let mut last: Vec<Option<f32>> = vec![None; tracks.len()];
    for (line, event) in events.iter_mut() {
        let line = *line;
        if let (Some(from), Some(track)) = (event.from, event.action.track())
            && let Some(prev) = last[track]
            && from < prev
        {
            return Err(format!(
                "line {line}: the range starts before {}'s previous event at {}",
                tracks[track].id,
                format_time(prev)
            ));
        }
        check_action(line, &mut event.action, &mut state, &mut walking, tracks)?;
        match &event.action {
            Action::Split { track, new, .. } => {
                last[*track] = Some(event.t);
                last[*new] = Some(event.t);
            }
            Action::Milestone { .. } => {}
            action => {
                if let Some(track) = action.track() {
                    last[track] = Some(event.t);
                }
            }
        }
    }
    Ok(())
}

/// Checks one event against the state of the tracks and updates the state. A leave fills in the
/// track it was walking with.
fn check_action(
    line: usize,
    action: &mut Action,
    state: &mut [State],
    walking: &mut [Option<usize>],
    tracks: &[Track],
) -> Result<(), String> {
    let name = |track: usize| tracks[track].id.as_str();
    match action {
        Action::Start { track, .. } => {
            if state[*track] != State::Waiting {
                return Err(format!(
                    "line {line}: track {} has already started",
                    name(*track)
                ));
            }
            state[*track] = State::Alive;
        }
        Action::Event { track } => alive(state, tracks, line, *track)?,
        Action::Move { track, .. } => {
            alive(state, tracks, line, *track)?;
            walking[*track] = None;
        }
        Action::Split { track, new, .. } => {
            alive(state, tracks, line, *track)?;
            walking[*track] = None;
            if state[*new] != State::Waiting {
                return Err(format!(
                    "line {line}: track {} has already started",
                    name(*new)
                ));
            }
            state[*new] = State::Alive;
        }
        Action::Merge { track, into } => {
            alive(state, tracks, line, *track)?;
            if *track == *into {
                return Err(format!(
                    "line {line}: track {} cannot merge into itself",
                    name(*track)
                ));
            }
            alive(state, tracks, line, *into)?;
            end_track(state, walking, *track);
        }
        Action::Join { track, with } => {
            let (track, with) = (*track, *with);
            alive(state, tracks, line, track)?;
            alive(state, tracks, line, with)?;
            if track == with {
                return Err(format!(
                    "line {line}: track {} cannot walk with itself",
                    name(track)
                ));
            }
            if let Some(other) = walking[track] {
                return Err(format!(
                    "line {line}: {} is already walking with {}; leave first",
                    name(track),
                    name(other)
                ));
            }
            if let Some(other) = walking[with] {
                return Err(format!(
                    "line {line}: {} is walking with {}; join {} instead",
                    name(with),
                    name(other),
                    name(other)
                ));
            }
            if walking.contains(&Some(track)) {
                return Err(format!(
                    "line {line}: {} has someone walking with it; they must leave first",
                    name(track)
                ));
            }
            walking[track] = Some(with);
        }
        Action::Leave { track, with, .. } => {
            alive(state, tracks, line, *track)?;
            let Some(other) = walking[*track].take() else {
                return Err(format!(
                    "line {line}: {} is not walking with anyone",
                    name(*track)
                ));
            };
            *with = other;
        }
        Action::Milestone { track } => {
            if let Some(track) = *track {
                alive(state, tracks, line, track)?;
            }
        }
        Action::End { track } => {
            alive(state, tracks, line, *track)?;
            end_track(state, walking, *track);
        }
    }
    Ok(())
}

/// Fails unless the track is alive: started, and not yet ended or merged.
fn alive(state: &[State], tracks: &[Track], line: usize, track: usize) -> Result<(), String> {
    match state[track] {
        State::Alive => Ok(()),
        State::Waiting => Err(format!(
            "line {line}: track {} has not started",
            tracks[track].id
        )),
        State::Ended => Err(format!("line {line}: track {} has ended", tracks[track].id)),
    }
}

/// Ends a track. It stops walking, and anyone walking with it leaves at once.
fn end_track(state: &mut [State], walking: &mut [Option<usize>], track: usize) {
    state[track] = State::Ended;
    walking[track] = None;
    for partner in walking.iter_mut() {
        if *partner == Some(track) {
            *partner = None;
        }
    }
}

/// Parses timeline source. Errors name the 1-based line they come from.
///
/// An event line starts with its time, or with a range such as `1990-1995`. Only move, join, leave
/// and merge take a range: the event happens at the end of it, and its curve runs across all of it.
/// `join <track> <other>` makes a track walk beside another from then on, and `leave <track>` ends
/// that walk. A track that walks with another moves with it, through its moves, until it leaves.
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

/// A milestone, placed: a diamond on its track, or the right end of a line across the plot.
#[derive(Clone, Debug, PartialEq)]
pub struct Milestone {
    pub id: String,
    pub t: f32,
    /// The track it sits on, or None for a milestone across every lane.
    pub track: Option<usize>,
    /// A track milestone's diamond centre, or the right end of a drawing-wide one's line.
    pub at: Point,
    pub label: String,
    /// The track's colour; empty for a drawing-wide milestone.
    pub colour: String,
    /// Where the label's box is, and whether its text is right aligned.
    pub rect: [f32; 4],
    pub align_right: bool,
    /// Where the label's text is, for its background.
    pub ink: [f32; 4],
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
    pub milestones: Vec<Milestone>,
    pub look: Look,
    pub lanes_declared: bool,
    /// Per track, the y spans where its lines bend. The threads style keeps its waves off them.
    pub bends: Vec<Vec<(f32, f32)>>,
    /// Per track, the stretches of its line where it walks with another track.
    pub walks: Vec<Vec<Walk>>,
}

/// A stretch of a track's line, between two heights, where the track walks with another track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walk {
    pub lo: f32,
    pub hi: f32,
    pub with: usize,
}

impl Layout {
    /// The track that a track walks with at a height, if it is walking then.
    pub fn walking_with(&self, track: usize, y: f32) -> Option<usize> {
        self.walks
            .get(track)?
            .iter()
            .find(|w| y >= w.lo - 1e-3 && y <= w.hi + 1e-3)
            .map(|w| w.with)
    }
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

    /// Gives the track the slot of another track in the lane, without taking a slot of its own.
    fn share(&mut self, track: usize, with: usize, lane: usize) {
        if self.of.contains_key(&(track, lane)) {
            return;
        }
        let slot = self.slot(with, lane);
        self.of.insert((track, lane), slot);
    }

    fn slot(&self, track: usize, lane: usize) -> usize {
        self.of.get(&(track, lane)).copied().unwrap_or(0)
    }

    fn count(&self, lane: usize) -> usize {
        self.counts.get(lane).copied().unwrap_or(0)
    }
}

/// The lane each event happens in, and the slots of every track. Slots are fixed by the events
/// alone, so a track's line never moves while it stays in one lane. A walking track has no slot of
/// its own: it sits beside its partner. When it leaves, it takes a slot in the lane it goes to.
fn settle(tl: &Timeline) -> (Vec<usize>, Slots) {
    let mut now = vec![0usize; tl.tracks.len()];
    let mut slots = Slots {
        of: HashMap::new(),
        counts: vec![0; tl.lanes.len().max(1)],
    };
    let mut lanes = Vec::with_capacity(tl.events.len());
    for (i, event) in tl.events.iter().enumerate() {
        let lane = match event.action {
            Action::Start { track, lane } | Action::Move { track, lane } => {
                slots.enter(track, lane);
                now[track] = lane;
                lane
            }
            Action::Split { track, new, lane } => {
                let lane = lane.unwrap_or(now[track]);
                if leaves_lane_later(tl, i, new, lane) {
                    slots.share(new, track, lane);
                } else {
                    slots.enter(new, lane);
                }
                now[new] = lane;
                lane
            }
            Action::Join { track, with } => {
                now[track] = now[with];
                now[with]
            }
            Action::Leave { track, with, lane } => {
                let lane = lane.unwrap_or(now[with]);
                slots.enter(track, lane);
                now[track] = lane;
                lane
            }
            Action::Event { track } | Action::Merge { track, .. } | Action::End { track } => {
                now[track]
            }
            Action::Milestone { track: Some(track) } => now[track],
            Action::Milestone { track: None } => 0,
        };
        lanes.push(lane);
    }
    (lanes, slots)
}

/// Whether a track's next move or lane leave, after event `after`, takes it out of the lane. A split
/// that stays in its parent's lane until then shares the parent's slot, so it branches off the
/// parent's line rather than sitting beside it.
fn leaves_lane_later(tl: &Timeline, after: usize, track: usize, lane: usize) -> bool {
    tl.events[after + 1..]
        .iter()
        .find_map(|event| match event.action {
            Action::Move {
                track: moved,
                lane: to,
            } if moved == track => Some(to != lane),
            Action::Leave {
                track: moved,
                lane: Some(to),
                ..
            } if moved == track => Some(to != lane),
            _ => None,
        })
        .unwrap_or(false)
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
/// The same box, as tall as `height` and centred on `y`.
fn tall([l, _, r, _]: [f32; 4], y: f32, height: f32) -> [f32; 4] {
    [l, y - height / 2.0, r, y + height / 2.0]
}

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
    milestones: Vec<Milestone>,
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
            Action::Move { track, .. }
            | Action::Merge { track, .. }
            | Action::Join { track, .. }
            | Action::Leave { track, .. } => {
                out[i].0 = last[track];
                last[track] = Some(event.t);
            }
            Action::Split { track, new, .. } => {
                last[track] = Some(event.t);
                last[new] = Some(event.t);
            }
            Action::End { track } => last[track] = None,
            Action::Milestone { .. } => {}
        }
    }
    let mut next: Vec<Option<f32>> = vec![None; tl.tracks.len()];
    for (i, event) in tl.events.iter().enumerate().rev() {
        match event.action {
            Action::Start { track, .. } | Action::Event { track } | Action::End { track } => {
                next[track] = Some(event.t)
            }
            Action::Move { track, .. }
            | Action::Merge { track, .. }
            | Action::Join { track, .. }
            | Action::Leave { track, .. } => {
                out[i].1 = next[track];
                next[track] = Some(event.t);
            }
            Action::Milestone { .. } => {}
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
/// line (zero for the rest). An arriving curve (a move, join, leave or merge) takes its height from the
/// gap to the track's previous event. A split's new track takes it from the gap to its next event. A
/// curve takes 60% of its gap, within 24 and 120 units in the chart style or 12 and 40 in the threads
/// style, and never more than 90% of it. A curve with a time range runs exactly across that range.
fn transition_heights(tl: &Timeline, scale: &Scale) -> Vec<f32> {
    let (least, most) = match tl.look {
        Look::Chart => (MIN_SHIFT, MAX_SHIFT),
        Look::Threads => (THREAD_MIN_SHIFT, THREAD_MAX_SHIFT),
    };
    // Per track, the time and height of the curve its split leaves for it, which runs forward
    // through the gap to its next event.
    let mut forward: Vec<Option<(f32, f32)>> = vec![None; tl.tracks.len()];
    neighbours(tl)
        .into_iter()
        .zip(&tl.events)
        .map(|((before, after), event)| {
            let y = scale.y(event.t);
            if let Some(from) = event.from {
                return scale.sign() * (y - scale.y(from));
            }
            let (gap, arriving) = match event.action {
                Action::Move { track, .. }
                | Action::Merge { track, .. }
                | Action::Join { track, .. }
                | Action::Leave { track, .. } => {
                    ((y - scale.y(before.unwrap_or(tl.t_min))).abs(), Some(track))
                }
                Action::Split { .. } => ((scale.y(after.unwrap_or(tl.t_max)) - y).abs(), None),
                Action::Start { .. }
                | Action::Event { .. }
                | Action::End { .. }
                | Action::Milestone { .. } => return 0.0,
            };
            let mut height = (ROOM_SHARE * gap).clamp(least, most).min(FREE_SHARE * gap);
            if let Action::Split { new, .. } = event.action {
                forward[new] = Some((event.t, height));
            }
            // A split's curve has already taken part of the gap its track arrives across, so the
            // arriving curve takes what is left. Otherwise the two would overlap and fold back.
            if let (Some(track), Some(before)) = (arriving, before)
                && let Some((at, taken)) = forward[track]
                && at == before
            {
                height = height.min(FREE_SHARE * gap - taken).max(0.0);
            }
            height
        })
        .collect()
}

/// A walk that is open: the track stays JOIN_GAP to one side of its partner until it leaves.
#[derive(Clone, Copy, Debug)]
struct Walking {
    with: usize,
    /// -1 when the track is on the earlier side of its partner, +1 when it is on the later side.
    side: f32,
    /// The height the walk began at.
    start: f32,
}

/// What every pass over the events shares.
struct Frame<'a> {
    tl: &'a Timeline,
    scale: Scale,
    w: f32,
    lane_of: Vec<usize>,
    heights: Vec<f32>,
    left: f32,
    right: f32,
    lane_w: f32,
    slots: Slots,
}

impl Frame<'_> {
    /// The x of a track's slot in a lane.
    fn x_of(&self, track: usize, lane: usize) -> f32 {
        let n = self.slots.count(lane) as f32;
        let lane_left = self.left + lane as f32 * self.lane_w;
        lane_left + self.lane_w * (self.slots.slot(track, lane) as f32 + 1.0) / (n + 1.0)
    }
}

/// The lines, walks and notes that one pass over the events makes.
struct Built {
    paths: Vec<Vec<Point>>,
    bends: Vec<Vec<(f32, f32)>>,
    walks: Vec<Vec<Walk>>,
    marks: Vec<Mark>,
    labels: Vec<Label>,
    milestones: Vec<Milestone>,
}

/// A milestone as the pass meets it. A track's diamond is placed once every line is known.
struct Pending {
    track: Option<usize>,
    t: f32,
    y: f32,
    id: String,
    label: String,
}

/// One pass over the events. A walk copies its partner's line, so prev holds the lines the last
/// pass drew: a partner's later moves are then known before the walk is closed.
struct Pass<'a> {
    frame: &'a Frame<'a>,
    prev: Option<&'a [Vec<Point>]>,
    alive: Vec<Option<f32>>,
    paths: Vec<Vec<Point>>,
    bends: Vec<Vec<(f32, f32)>>,
    walking: Vec<Option<Walking>>,
    walks: Vec<Vec<Walk>>,
    notes: Notes,
    /// Event dots on walking tracks, placed once every line is known: the track, the time, the
    /// height and the label.
    dots: Vec<(usize, f32, f32, String)>,
    /// The milestones of the pass, placed when its lines are finished.
    milestones: Vec<Pending>,
}

impl<'a> Pass<'a> {
    fn new(frame: &'a Frame<'a>, prev: Option<&'a [Vec<Point>]>) -> Self {
        let n = frame.tl.tracks.len();
        Pass {
            frame,
            prev,
            alive: vec![None; n],
            paths: vec![Vec::new(); n],
            bends: vec![Vec::new(); n],
            walking: vec![None; n],
            walks: vec![Vec::new(); n],
            notes: Notes {
                w: frame.w,
                colours: frame.tl.tracks.iter().map(|t| t.colour.clone()).collect(),
                marks: Vec::new(),
                labels: Vec::new(),
                milestones: Vec::new(),
            },
            dots: Vec::new(),
            milestones: Vec::new(),
        }
    }

    fn sign(&self) -> f32 {
        self.frame.scale.sign()
    }

    /// The height a curve leaves its line at, when it arrives at y after h units.
    fn depart(&self, y: f32, h: f32) -> f32 {
        y - self.sign() * h
    }

    /// A track's line up to a height: as the last pass drew it, or as it stands so far, held
    /// straight on to the height.
    fn line_through(&self, track: usize, y: f32) -> Vec<Point> {
        let mut line = match self.prev {
            Some(prev) => prev[track].clone(),
            None => self.paths[track].clone(),
        };
        if let (Some(x), Some(last)) = (self.alive[track], line.last().copied())
            && (y - last[1]) * self.sign() > 0.0
        {
            line_to(&mut line, [x, y]);
        }
        line
    }

    /// Where a track is at a height, from the last pass or from the walk so far.
    fn x_now(&self, track: usize, y: f32) -> Option<f32> {
        match (self.prev, self.walking[track]) {
            (None, Some(walk)) => {
                let partner = x_at(&self.line_through(walk.with, y), y)?;
                Some(partner + walk.side * JOIN_GAP)
            }
            (None, None) => self.alive[track],
            (Some(_), _) => x_at(&self.line_through(track, y), y),
        }
    }

    /// Ends a track's walk at a height. The track's line follows its partner's, offset beside it,
    /// from the start of the walk down to the height; the track is then where that line ends.
    fn close_walk(&mut self, track: usize, to_y: f32) {
        let Some(walk) = self.walking[track].take() else {
            return;
        };
        let (lo, hi) = span(walk.start, to_y);
        let mut follow = clip_y(&self.line_through(walk.with, to_y), lo, hi);
        for point in &mut follow {
            point[0] += walk.side * JOIN_GAP;
        }
        if let Some(last) = follow.last() {
            self.alive[track] = Some(last[0]);
        }
        self.paths[track].extend(follow);
        self.walks[track].push(Walk {
            lo,
            hi,
            with: walk.with,
        });
    }

    /// Moves a track along a curve that leaves its line at depart and arrives at to. Returns false
    /// when the track is not alive.
    fn arrive(&mut self, track: usize, depart: f32, to: Point) -> bool {
        self.close_walk(track, depart);
        let Some(x) = self.alive[track] else {
            return false;
        };
        let path = &mut self.paths[track];
        line_to(path, [x, depart]);
        curve_to(path, to);
        self.bends[track].push(span(depart, to[1]));
        self.alive[track] = Some(to[0]);
        true
    }

    /// Holds a track at a height: its walk ends there and its line runs straight to it. Returns the
    /// point, or None when the track is not alive.
    fn hold(&mut self, track: usize, y: f32) -> Option<Point> {
        self.close_walk(track, y);
        let x = self.alive[track]?;
        line_to(&mut self.paths[track], [x, y]);
        Some([x, y])
    }

    /// A track has ended or merged at a height. Anyone walking with it leaves there, straight on.
    fn retire(&mut self, track: usize, y: f32) {
        self.alive[track] = None;
        for other in 0..self.walking.len() {
            if self.walking[other].is_some_and(|walk| walk.with == track) {
                self.close_walk(other, y);
            }
        }
    }

    /// Runs one event: the lines it moves, and the dot or label it leaves.
    fn event(&mut self, i: usize, event: &Event) {
        let (t, y) = (event.t, self.frame.scale.y(event.t));
        let lane = self.frame.lane_of.get(i).copied().unwrap_or(0);
        let h = self.frame.heights.get(i).copied().unwrap_or(0.0);
        let depart = self.depart(y, h);
        let label = event.label.as_str();
        match event.action {
            Action::Start { track, .. } => {
                let at = [self.frame.x_of(track, lane), y];
                self.alive[track] = Some(at[0]);
                self.paths[track] = vec![at];
                self.notes.note(track, t, at, false, label, false);
            }
            Action::Event { track } => {
                if self.walking[track].is_some() {
                    self.dots.push((track, t, y, label.to_owned()));
                } else if let Some(x) = self.alive[track] {
                    self.notes.note(track, t, [x, y], false, label, true);
                }
            }
            Action::Move { track, .. } => {
                let to = [self.frame.x_of(track, lane), y];
                if self.arrive(track, depart, to) {
                    self.notes.note(track, t, to, false, label, false);
                }
            }
            Action::Leave { track, .. } => {
                let to = [self.frame.x_of(track, lane), y];
                if self.arrive(track, depart, to) {
                    self.notes.note(track, t, to, false, label, true);
                }
            }
            Action::Join { track, with } => {
                let (Some(x), Some(partner)) = (self.alive[track], self.x_now(with, y)) else {
                    return;
                };
                let side = if x < partner { -1.0 } else { 1.0 };
                let to = [partner + side * JOIN_GAP, y];
                if self.arrive(track, depart, to) {
                    self.walking[track] = Some(Walking {
                        with,
                        side,
                        start: y,
                    });
                    self.notes.note(track, t, to, false, label, true);
                }
            }
            Action::Split { track, new, .. } => {
                let Some(at) = self.hold(track, y) else {
                    return;
                };
                self.notes.note(track, t, at, false, label, false);
                let to = [self.frame.x_of(new, lane), y + self.sign() * h];
                self.paths[new] = vec![at];
                curve_to(&mut self.paths[new], to);
                self.bends[new].push(span(y, to[1]));
                self.alive[new] = Some(to[0]);
            }
            Action::Merge { track, into } => {
                let Some(x) = self.x_now(into, y) else {
                    return;
                };
                let to = [x, y];
                if self.arrive(track, depart, to) {
                    self.notes.note(into, t, to, false, label, false);
                    self.retire(track, y);
                }
            }
            Action::Milestone { track } => self.milestones.push(Pending {
                track,
                t,
                y,
                id: event.id.clone().unwrap_or_default(),
                label: label.to_owned(),
            }),
            Action::End { track } => {
                let Some(at) = self.hold(track, y) else {
                    return;
                };
                self.notes.note(track, t, at, true, label, true);
                self.retire(track, y);
            }
        }
    }

    /// Closes the walks still open at the last time, runs every line a little past it, and then
    /// places the dots of the walking tracks on their finished lines.
    fn finish(&mut self) {
        let tail = self.frame.scale.y(self.frame.tl.t_max) + self.sign() * TAIL;
        for track in 0..self.walking.len() {
            self.close_walk(track, tail);
        }
        for track in 0..self.alive.len() {
            let (Some(x), Some(last)) = (self.alive[track], self.paths[track].last().copied())
            else {
                continue;
            };
            if (tail - last[1]) * self.sign() > 0.0 {
                line_to(&mut self.paths[track], [x, tail]);
            }
        }
        for (track, t, y, label) in std::mem::take(&mut self.dots) {
            let x = x_at(&self.paths[track], y).unwrap_or_default();
            self.notes.note(track, t, [x, y], false, &label, true);
        }
        let pending = std::mem::take(&mut self.milestones);
        let placed: Vec<Milestone> = pending
            .into_iter()
            .filter_map(|p| self.place_milestone(p))
            .collect();
        self.notes.milestones.extend(placed);
    }

    /// Places a milestone. A track's diamond sits on its line at the milestone's height; a
    /// drawing-wide one ends at the right of the plot. None when its track has no line there.
    fn place_milestone(&self, p: Pending) -> Option<Milestone> {
        let right = self.frame.right;
        let (at, colour) = match p.track {
            Some(track) => {
                let x = x_at(&self.paths[track], p.y).or(self.alive[track])?;
                ([x, p.y], self.frame.tl.tracks[track].colour.clone())
            }
            None => ([right, p.y], String::new()),
        };
        let width = text_width(&p.label, TITLE_TEXT).min(LABEL_WIDTH);
        let (rect, align_right, centre) = match p.track {
            Some(_) => {
                let (rect, align_right) = label_box(self.frame.w, at);
                (rect, align_right, at[1])
            }
            None => {
                let rise = at[1] - WIDE_LABEL_RISE;
                let rect = [right - LABEL_WIDTH, rise, right, rise];
                (rect, true, rise)
            }
        };
        let rect = tall(rect, centre, MILESTONE_BOX);
        Some(Milestone {
            id: p.id,
            t: p.t,
            track: p.track,
            at,
            label: p.label,
            colour,
            rect,
            align_right,
            ink: ink_box(rect, width, align_right, centre, TITLE_TEXT),
        })
    }

    fn into_built(self) -> Built {
        Built {
            paths: self.paths,
            bends: self.bends,
            walks: self.walks,
            marks: self.notes.marks,
            labels: self.notes.labels,
            milestones: self.notes.milestones,
        }
    }
}

/// Walks the events in time order and builds every line. prev holds the lines of the pass before.
fn walk_events(frame: &Frame<'_>, prev: Option<&[Vec<Point>]>) -> Built {
    let mut pass = Pass::new(frame, prev);
    for (i, event) in frame.tl.events.iter().enumerate() {
        pass.event(i, event);
    }
    pass.finish();
    pass.into_built()
}

/// The x where a polyline crosses a height, interpolated along the segment that crosses it.
fn x_at(points: &[Point], y: f32) -> Option<f32> {
    if let [only] = points {
        return ((only[1] - y).abs() <= 1e-3).then_some(only[0]);
    }
    points.windows(2).find_map(|pair| {
        let (a, b) = (pair[0], pair[1]);
        let (lo, hi) = span(a[1], b[1]);
        if y < lo - 1e-3 || y > hi + 1e-3 {
            return None;
        }
        let f = if (b[1] - a[1]).abs() <= f32::EPSILON {
            0.0
        } else {
            ((y - a[1]) / (b[1] - a[1])).clamp(0.0, 1.0)
        };
        Some(a[0] + (b[0] - a[0]) * f)
    })
}

/// Lays the timeline out for a box of the given size. Pure: the same input gives the same layout.
pub fn layout(tl: &Timeline, w: f32, h: f32) -> Layout {
    let left = GUTTER;
    let right = (w - MARGIN).max(left + 1.0);
    let top = match tl.look {
        Look::Chart => HEADER,
        Look::Threads => HEADER + THREAD_NAME_ROOM,
    };
    let bottom = (h - FOOTER).max(top + 1.0);
    let scale = Scale::new(tl, top, bottom);
    let lane_w = (right - left) / tl.lanes.len().max(1) as f32;
    let (lane_of, slots) = settle(tl);
    let frame = Frame {
        tl,
        scale,
        w,
        lane_of,
        heights: transition_heights(tl, &scale),
        left,
        right,
        lane_w,
        slots,
    };
    let mut built = walk_events(&frame, None);
    for _ in 0..WALK_PASSES {
        let next = walk_events(&frame, Some(built.paths.as_slice()));
        let settled = next.paths == built.paths;
        built = next;
        if settled {
            break;
        }
    }
    let Built {
        paths,
        bends,
        walks,
        marks,
        labels,
        milestones,
    } = built;
    let lane_left = |lane: usize| left + lane as f32 * lane_w;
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
        marks,
        labels,
        milestones,
        look: tl.look,
        lanes_declared: tl.lanes_declared,
        bends,
        walks,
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
    for m in lay.milestones.iter().filter(|m| keep(m.t)) {
        if m.track.is_none() {
            let y = m.at[1];
            parts.path(
                "line",
                &[[left, y], [right, y]],
                dashed_style(WIDE_COLOUR, WIDE_LINE),
            );
        } else {
            diamond_at(parts, m.at, DIAMOND, &m.colour, "#ffffff", DIAMOND_OUTLINE);
        }
    }
    for m in lay
        .milestones
        .iter()
        .filter(|m| keep(m.t) && !m.label.is_empty())
    {
        let fill = band_at(&lay.bands, (m.ink[0] + m.ink[2]) / 2.0);
        parts.boxed("rect", pad(m.ink), None, backing_style(fill));
        let align = if m.align_right {
            Align::Right
        } else {
            Align::Left
        };
        let style = text_style(TITLE_TEXT, align, None);
        parts.boxed("text", m.rect, Some(m.label.clone()), style);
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
    let (x, y) = (rgb(a), rgb(b));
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
    wave_from(id, y, nearest_bend(bends, y))
}

/// How far a height is from the nearest bend: infinitely far when there are no bends.
fn nearest_bend(bends: &[(f32, f32)], y: f32) -> f32 {
    bends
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
        .fold(f32::INFINITY, f32::min)
}

/// The sway of a thread with this id, at a height that is `nearest` units from a bend.
fn wave_from(id: &str, y: f32, nearest: f32) -> f32 {
    let weight = (nearest / WAVE_BLEND).min(1.0);
    let phase = (fnv(id) % 6283) as f32 / 1000.0;
    WAVE_AMPLITUDE * (std::f32::consts::TAU * y / WAVE_PERIOD + phase).sin() * weight
}

/// The sway of a track's line at a height. While the track walks with another, both sway with the
/// partner's thread and the bends of both, so they move together and do not tangle.
fn sway(lay: &Layout, tl: &Timeline, track: usize, y: f32) -> f32 {
    match lay.walking_with(track, y) {
        Some(with) => {
            let near = nearest_bend(&lay.bends[with], y).min(nearest_bend(&lay.bends[track], y));
            wave_from(&tl.tracks[with].id, y, near)
        }
        None => wave_offset(&tl.tracks[track].id, y, &lay.bends[track]),
    }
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

/// A diamond centred on a point, filled and outlined: a milestone's mark.
fn diamond_at(parts: &mut Parts, [x, y]: Point, half: f32, fill: &str, stroke: &str, width: f32) {
    let rect = [x - half, y - half, x + half, y + half];
    parts.boxed("diamond", rect, None, outline_style(fill, stroke, width));
}

fn outline_style(fill: &str, stroke: &str, width: f32) -> Style {
    Style {
        stroke: stroke.into(),
        fill: fill.into(),
        stroke_width: width,
        corner_radius: 0.0,
        ..Style::default()
    }
}

fn dashed_style(colour: &str, width: f32) -> Style {
    Style {
        dash: Dash::Dashed,
        ..line_style(colour, width)
    }
}

/// How far a milestone's point moves in the element's own units when drawn: in the threads style,
/// its track's sway and the scroll of the replay. Nothing moves in the chart style.
fn offset(lay: &Layout, tl: &Timeline, m: &Milestone, until: Option<f32>) -> Point {
    match lay.look {
        Look::Chart => [0.0, 0.0],
        Look::Threads => {
            let wave = m.track.map_or(0.0, |track| sway(lay, tl, track, m.at[1]));
            [wave, follow(lay, until)]
        }
    }
}

/// The threads style: each track a glowing thread rising through time on a night sky, with a bright
/// head at its tip and its name riding above the head. Every part is opaque.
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

    for m in lay
        .milestones
        .iter()
        .filter(|m| keep(m.t) && m.track.is_none())
    {
        let [_, dy] = offset(lay, tl, m, until);
        let y = m.at[1] + dy;
        if inside(y) {
            let line = [[lay.plot[0], y], [lay.plot[2], y]];
            parts.path("line", &line, dashed_style(THREAD_AXIS, WIDE_THREADS_LINE));
        }
    }

    // Each thread, as far as it has got; its tip carries its head.
    let mut tips: Vec<Option<Point>> = vec![None; tl.tracks.len()];
    for run in &lay.runs {
        let mut points: Vec<Point> = run
            .points
            .iter()
            .map(|&p| [p[0] + sway(lay, tl, run.track, p[1]), p[1]])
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
        let x = x + sway(lay, tl, mark.track, mark.at[1]);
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

    for m in lay
        .milestones
        .iter()
        .filter(|m| keep(m.t) && m.track.is_some())
    {
        let [dx, dy] = offset(lay, tl, m, until);
        let at = [m.at[0] + dx, m.at[1] + dy];
        if inside(at[1]) {
            diamond_at(
                parts,
                at,
                DIAMOND_THREADS,
                &lighten(&m.colour, 0.35),
                "#ffffff",
                WIDE_LINE,
            );
        }
    }
    // A milestone's label stays up once the head has passed it, so it is kept, not only shown.
    for m in lay
        .milestones
        .iter()
        .filter(|m| keep(m.t) && !m.label.is_empty())
    {
        let [dx, dy] = offset(lay, tl, m, until);
        let [l, t, r, b] = m.rect;
        let y = (t + b) / 2.0 + dy;
        if inside(y) {
            let align = if m.align_right {
                Align::Right
            } else {
                Align::Left
            };
            let colour = if m.track.is_some() {
                MARK_LABEL
            } else {
                THREAD_LABEL
            };
            let style = text_style(MARK_TEXT, align, Some(colour));
            parts.boxed(
                "text",
                [l + dx, y - 9.0, r + dx, y + 9.0],
                Some(m.label.clone()),
                style,
            );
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

    // The heads sit at the tips that are on screen, and the names go over them.
    let heads: Vec<Option<Point>> = tips
        .iter()
        .map(|tip| tip.filter(|p| inside(p[1])))
        .collect();
    for (track, head) in heads.iter().enumerate() {
        let Some([x, y]) = *head else { continue };
        let colour = tl.tracks[track].colour.as_str();
        let style = if ended[track] {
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
        parts.boxed("ellipse", rect, None, style);
    }
    draw_names(parts, tl, lay, &heads, shift, h);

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

/// A name to draw above a head, or between two heads that share one name.
struct Name {
    /// The track the name is ordered by: the first of two that share a name.
    index: usize,
    x: f32,
    /// The height of the head, or of the midpoint of two shared heads.
    y: f32,
    text: String,
    colour: String,
    /// The colour of the leader line that joins a raised name to its head.
    leader: String,
}

/// Draws the names above the heads. A name that would overprint an earlier one is raised a row
/// toward the future, with a thin leader down to its head. A name that still clashes after the
/// last row is left out; its head stays.
fn draw_names(
    parts: &mut Parts,
    tl: &Timeline,
    lay: &Layout,
    heads: &[Option<Point>],
    shift: f32,
    h: f32,
) {
    let sign = lay.scale.sign();
    let mut names = name_candidates(tl, lay, heads, shift);
    names.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.index.cmp(&b.index)));
    let mut placed: Vec<[f32; 4]> = Vec::new();
    for name in &names {
        let width = (text_width(&name.text, NAME_TEXT) + 12.0).min(LABEL_WIDTH);
        for row in 0..=NAME_ROWS {
            let y = name.y + sign * (NAME_OFFSET + NAME_ROW * row as f32);
            if !(0.0..=h).contains(&y) {
                break;
            }
            let rect = [name.x - width / 2.0, y - 9.0, name.x + width / 2.0, y + 9.0];
            if placed.iter().any(|other| clashes(*other, rect)) {
                continue;
            }
            placed.push(rect);
            if row > 0 {
                let from = [name.x, name.y + sign * (HEAD_RADIUS + 2.0)];
                let to = [name.x, y - sign * 9.0];
                parts.path("line", &[from, to], line_style(&name.leader, 1.0));
            }
            let style = text_style(NAME_TEXT, Align::Center, Some(&name.colour));
            parts.boxed("text", rect, Some(name.text.clone()), style);
            break;
        }
    }
}

/// The names to draw. Each head has one, except that two heads walking together, close enough to
/// touch, share one name between them.
fn name_candidates(tl: &Timeline, lay: &Layout, heads: &[Option<Point>], shift: f32) -> Vec<Name> {
    let mut names = Vec::new();
    let mut shared = vec![false; heads.len()];
    for track in 0..heads.len() {
        let Some(head) = heads[track] else { continue };
        let Some(with) = lay.walking_with(track, head[1] - shift) else {
            continue;
        };
        let Some(partner) = heads.get(with).copied().flatten() else {
            continue;
        };
        if shared[track] || shared[with] || (partner[0] - head[0]).abs() >= JOINT_NEAR {
            continue;
        }
        shared[track] = true;
        shared[with] = true;
        let (first, second) = (track.min(with), track.max(with));
        let (before, after) = if track < with {
            (head, partner)
        } else {
            (partner, head)
        };
        names.push(shared_name(tl, first, second, before, after));
    }
    for (track, head) in heads.iter().enumerate() {
        let Some([x, y]) = *head else { continue };
        if shared[track] {
            continue;
        }
        let colour = &tl.tracks[track].colour;
        names.push(Name {
            index: track,
            x,
            y,
            text: tl.tracks[track].label.clone(),
            colour: lighten(colour, 0.35),
            leader: mix(colour, BACKGROUND, 0.5),
        });
    }
    names
}

/// The one name for two walking heads: both labels in declaration order, in the lighter of their
/// two name colours, over the midpoint between the heads.
fn shared_name(tl: &Timeline, a: usize, b: usize, head_a: Point, head_b: Point) -> Name {
    let (ca, cb) = (
        lighten(&tl.tracks[a].colour, 0.35),
        lighten(&tl.tracks[b].colour, 0.35),
    );
    let colour = if luma(&ca) >= luma(&cb) { ca } else { cb };
    Name {
        index: a,
        x: (head_a[0] + head_b[0]) / 2.0,
        y: (head_a[1] + head_b[1]) / 2.0,
        text: format!("{} & {}", tl.tracks[a].label, tl.tracks[b].label),
        colour,
        leader: mix(&tl.tracks[a].colour, BACKGROUND, 0.5),
    }
}

/// Whether two name boxes overprint, once the first is padded sideways.
fn clashes(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] - NAME_PAD < b[2] && b[0] < a[2] + NAME_PAD && a[1] < b[3] && b[1] < a[3]
}

/// The red, green and blue of a #rrggbb colour, each from 0 to 255. A malformed colour reads as 0.
fn rgb(colour: &str) -> [f32; 3] {
    [1, 3, 5].map(|i| {
        colour
            .get(i..i + 2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .unwrap_or(0) as f32
    })
}

/// How bright a #rrggbb colour looks, as the eye weighs its channels.
fn luma(colour: &str) -> f32 {
    let [r, g, b] = rgb(colour);
    0.2126 * r + 0.7152 * g + 0.0722 * b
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

/// A milestone of a timeline element, with where it is now, in world coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkSpot {
    pub id: String,
    pub t: f32,
    pub track: Option<usize>,
    pub label: String,
    pub point: [f32; 2],
    /// False before the replay reaches it, or when it has scrolled or been clipped outside the box.
    pub shown: bool,
}

/// Every milestone of a timeline element. Points honour the element's replay time and the threads
/// style's scroll. An element that does not parse has none.
pub fn marks(e: &Element) -> Vec<MarkSpot> {
    let Some(data) = e.timeline.as_ref() else {
        return Vec::new();
    };
    spots(e, &data.text, data.until)
}

/// The milestones of a timeline as its final picture shows them, whatever cut time it is replayed to.
pub fn final_marks(e: &Element) -> Vec<MarkSpot> {
    let Some(data) = e.timeline.as_ref() else {
        return Vec::new();
    };
    spots(e, &data.text, None)
}

/// Where a milestone is in the final picture, in world coordinates, when it lies inside the box.
pub fn final_mark_point(e: &Element, id: &str) -> Option<[f32; 2]> {
    final_marks(e)
        .into_iter()
        .find(|m| m.id == id && m.shown)
        .map(|m| m.point)
}

/// The milestones of `text` laid out in `e`'s box, with the picture cut at `until`.
fn spots(e: &Element, text: &str, until: Option<f32>) -> Vec<MarkSpot> {
    let Ok(tl) = parse(text) else {
        return Vec::new();
    };
    let lay = layout(&tl, e.w, e.h);
    lay.milestones
        .iter()
        .map(|m| {
            let [dx, dy] = offset(&lay, &tl, m, until);
            let local = [m.at[0] + dx, m.at[1] + dy];
            let reached = until.is_none_or(|cut| m.t <= cut);
            let inside = (0.0..=e.w).contains(&local[0]) && (0.0..=e.h).contains(&local[1]);
            MarkSpot {
                id: m.id.clone(),
                t: m.t,
                track: m.track,
                label: m.label.clone(),
                point: [e.x + local[0], e.y + local[1]],
                shown: reached && inside,
            }
        })
        .collect()
}

/// Where a milestone is, in world coordinates, when it is shown. None for an unknown id, or one
/// the replay has not reached or has scrolled out of view.
pub fn mark_point(e: &Element, id: &str) -> Option<[f32; 2]> {
    marks(e)
        .into_iter()
        .find(|m| m.id == id && m.shown)
        .map(|m| m.point)
}

/// The id of the shown milestone nearest a world point, if it is within `within` world units.
pub fn nearest_mark(e: &Element, world: [f32; 2], within: f32) -> Option<String> {
    marks(e)
        .into_iter()
        .filter(|m| m.shown)
        .map(|m| ((m.point[0] - world[0]).hypot(m.point[1] - world[1]), m.id))
        .filter(|(distance, _)| *distance <= within)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// The ids of the milestones a source shows. A source that does not parse has none.
pub fn mark_ids(text: &str) -> BTreeSet<String> {
    parse(text)
        .map(|tl| tl.events.iter().filter_map(|e| e.id.clone()).collect())
        .unwrap_or_default()
}

/// The first arrow that starts or ends on a milestone of this timeline.
pub fn attached_arrow(document: &Document, timeline: &str, mark: &str) -> Option<String> {
    document
        .elements
        .iter()
        .filter(|e| crate::geometry::is_connector(e))
        .find(|arrow| {
            arrow.bindings.as_ref().is_some_and(|b| {
                [(&b.start_id, &b.start_anchor), (&b.end_id, &b.end_anchor)]
                    .into_iter()
                    .any(|(id, anchor)| {
                        id.as_deref() == Some(timeline)
                            && matches!(anchor, Some(Anchor::Mark(m)) if m == mark)
                    })
            })
        })
        .map(|arrow| arrow.id.clone())
}

/// The pin, if any, sitting on a milestone or data point of a host: a pin keeps one binding
/// naming its host and mark the same way an arrow's bound end does.
pub fn attached_pin(document: &Document, host: &str, mark: &str) -> Option<String> {
    document
        .elements
        .iter()
        .find(|e| {
            e.pin
                && e.bindings.as_ref().is_some_and(|b| {
                    b.start_id.as_deref() == Some(host)
                        && matches!(&b.start_anchor, Some(Anchor::Mark(m)) if m == mark)
                })
        })
        .map(|e| e.id.clone())
}

/// What stands in the way of removing a milestone or data point: an arrow bound to it, or a pin
/// sitting on it. Either would stop being drawn where it was, so a caller refuses the removal and
/// names whichever this is.
pub enum Attachment {
    Arrow(String),
    Pin(String),
}

/// The arrow or pin attached to a milestone or data point of a host, if either has one.
pub fn attached_to(document: &Document, host: &str, mark: &str) -> Option<Attachment> {
    attached_arrow(document, host, mark)
        .map(Attachment::Arrow)
        .or_else(|| attached_pin(document, host, mark).map(Attachment::Pin))
}

/// Gives each milestone its id. An id written after '@' must be unique in the timeline, and one
/// that repeats is an error. Other milestones take a slug of their label, or m<N> (N counts the
/// milestones in time order) when the label leaves nothing, with -2, -3 and so on added if taken.
fn name_milestones(events: &mut [(usize, Event)]) -> Result<(), String> {
    let mut written: HashMap<String, usize> = HashMap::new();
    for (line, event) in events.iter() {
        let Some(id) = event.id.as_ref() else {
            continue;
        };
        if let Some(first) = written.insert(id.clone(), *line) {
            return Err(format!(
                "line {line}: milestone @{id} is already used on line {first}"
            ));
        }
    }
    let mut taken: HashSet<String> = written.into_keys().collect();
    let mut count = 0;
    for (_, event) in events.iter_mut() {
        if !matches!(event.action, Action::Milestone { .. }) {
            continue;
        }
        count += 1;
        if event.id.is_some() {
            continue;
        }
        let base = slug(&event.label).unwrap_or_else(|| format!("m{count}"));
        let id = unused_id(&base, &taken);
        taken.insert(id.clone());
        event.id = Some(id);
    }
    Ok(())
}

/// A label as an id: lowercase letters and digits, every other character a '-', trimmed at the
/// ends and at most MAX_ID characters long. None when nothing is left.
fn slug(label: &str) -> Option<String> {
    let mapped: String = label
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let short: String = mapped.trim_matches('-').chars().take(MAX_ID).collect();
    let short = short.trim_end_matches('-').to_owned();
    (!short.is_empty()).then_some(short)
}

/// The base itself when nobody has it, otherwise the first of base-2, base-3 and so on that is free.
/// The base is ASCII, so cutting it to fit is safe.
fn unused_id(base: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_owned();
    }
    (2..=MAX_EVENTS + 1)
        .map(|n| {
            let suffix = format!("-{n}");
            let keep = base.len().min(MAX_ID - suffix.len());
            format!("{}{suffix}", &base[..keep])
        })
        .find(|id| !taken.contains(id))
        .unwrap_or_else(|| base.to_owned())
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
    fn a_split_then_a_move_stays_between_the_lane_centres_and_never_folds_back() {
        // Ivo splits off Ana in Work and then moves to Home, which is to the left of Work.
        for (direction, sign) in [("", -1.0), ("direction down\n", 1.0)] {
            let text = format!(
                "{direction}lane home Home\nlane school School\nlane work Work\ntrack ana X Ana\ntrack ivo Y Ivo\n1990 start ana home Born\n2008 move ana work First job\n2012 split ana ivo work Ivo joins\n2019 move ivo home Leaves\n2024 end ivo Retires\n2025 event ana Promotion"
            );
            let lay = layout(&parse(&text).expect("parses"), 760.0, 520.0);
            let home = mark_at(&lay, 1990.0).at[0];
            let work = mark_at(&lay, 2008.0).at[0];
            let line = line_of(&lay, 1);
            let tol = 1e-3;
            let (lo, hi) = (home.min(work) - tol, home.max(work) + tol);
            assert!(
                line.iter().all(|p| p[0] >= lo && p[0] <= hi),
                "a point is outside the span from {home} to {work}"
            );
            let step_x: Vec<f32> = line.windows(2).map(|w| w[1][0] - w[0][0]).collect();
            let towards_home = (home - work).signum();
            assert!(
                step_x.iter().all(|dx| dx * towards_home >= -tol),
                "the line reverses in x"
            );
            let step_y: Vec<f32> = line.windows(2).map(|w| w[1][1] - w[0][1]).collect();
            assert!(
                step_y.iter().all(|dy| dy * sign >= -tol),
                "the line folds back in time"
            );
        }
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

    /// The threads example that the threads tests read: people move between lanes, one shares a lane
    /// with another, and one walks beside another for a while.
    const MOVES_EXAMPLE: &str = "timeline
style threads
lane west Split
lane home Zagreb
lane east Vienna
track me #d4ff5e Me
track ana #ff7aa8 Ana
track ivo #7ab8ff Ivo
track kid #ffd166 Kid
0 start me home
0 start ivo home
2 start ana west
18 move ivo east Studies abroad
22 move ana home Moves in
24 move ivo home Comes back
28 move me east Job in Vienna
29 move ana east Follows
33 start kid east Born
40 move ivo west Moves to the coast
45 move me home
45 move ana home
45 move kid home
60 end ivo
";

    /// The walking example from the documentation.
    const TOGETHER_EXAMPLE: &str = "timeline
style threads
lane west Split
lane home Zagreb
lane east Vienna
track me #d4ff5e Me
track ana #ff7aa8 Ana
track ivo #7ab8ff Ivo
track kid #ffd166 Kid
0 start me home
0 start ivo home
2 start ana west
16-18 move ivo east Studies abroad
22 join ana me Meets Me
24 move ivo home Comes back
27-28 move me east Job in Vienna
33 start kid east Born
36 join kid me
40 move ivo west Moves to the coast
44-45 move me home Back home
50 leave kid Own way
60 end ivo
";

    fn track_index(tl: &Timeline, id: &str) -> usize {
        tl.tracks
            .iter()
            .position(|t| t.id == id)
            .expect("a declared track")
    }

    /// The name texts of the threads style: its text at the name size.
    fn names_of(children: &[Element]) -> Vec<&Element> {
        children
            .iter()
            .filter(|c| c.kind == "text" && c.style.font_size == Some(NAME_TEXT))
            .collect()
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

    fn overlaps(a: &Element, b: &Element) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    /// The error a source gives, which must be one.
    fn refused(text: &str) -> String {
        parse(text).expect_err("refused")
    }

    #[test]
    fn a_range_is_two_times_and_a_negative_time_is_still_one_time() {
        let tl = parse(
            "lane a A\nlane b B\ntrack x X\n-10 start x a\n-10--5 move x b Moves\n-5 event x",
        )
        .expect("parses");
        assert_eq!(tl.events[0].from, None);
        assert_eq!(tl.events[0].t, -10.0);
        assert_eq!(tl.events[1].from, Some(-10.0));
        assert_eq!(tl.events[1].t, -5.0);
        let tl = parse(
            "lane a A\nlane b B\ntrack x X\n1990 start x a\n1996-1998 move x b Moves\n2025 event x",
        )
        .expect("parses");
        assert_eq!((tl.events[1].from, tl.events[1].t), (Some(1996.0), 1998.0));
    }

    #[test]
    fn every_range_error_names_its_line() {
        assert_eq!(
            refused("lane a A\nlane b B\ntrack x X\n1990 start x a\n1995-1990 move x b"),
            "line 5: a range must go forward in time"
        );
        assert_eq!(
            refused("lane a A\ntrack x X\n1990-1995 start x a"),
            "line 3: only move, join, leave and merge take a time range"
        );
        assert_eq!(
            refused("lane a A\ntrack x X\n1990 start x a\n1995-2000 event x"),
            "line 4: only move, join, leave and merge take a time range"
        );
        assert_eq!(
            refused("lane a A\ntrack x X\n1990-x start x a"),
            "line 3: a range needs two finite times, such as 16-18"
        );
        assert_eq!(
            refused("lane a A\nlane b B\ntrack x X\n1990 start x a\n1980-1995 move x b"),
            "line 5: the range starts before x's previous event at 1990"
        );
    }

    #[test]
    fn join_and_leave_read_and_remember_whom_they_walk_with() {
        let tl = parse("lane a A\nlane b B\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 join x y\n3 leave x b Own way")
            .expect("parses");
        assert!(
            tl.events
                .iter()
                .any(|e| e.action == Action::Join { track: 0, with: 1 })
        );
        let leave = tl
            .events
            .iter()
            .find(|e| matches!(e.action, Action::Leave { .. }))
            .expect("a leave");
        assert_eq!(
            leave.action,
            Action::Leave {
                track: 0,
                with: 1,
                lane: Some(1)
            }
        );
        assert_eq!(leave.label, "Own way");
    }

    #[test]
    fn every_walk_error_names_its_line() {
        let three = "lane a A\ntrack x X\ntrack y Y\ntrack z Z\n1 start x a\n1 start y a\n1 start z a\n2 join x y\n";
        assert_eq!(
            refused("lane a A\ntrack x X\n1 start x a\n2 join x x"),
            "line 4: track x cannot walk with itself"
        );
        assert_eq!(
            refused(&format!("{three}3 join x z")),
            "line 9: x is already walking with y; leave first"
        );
        assert_eq!(
            refused(&format!("{three}3 join z x")),
            "line 9: x is walking with y; join y instead"
        );
        assert_eq!(
            refused(&format!("{three}3 join y z")),
            "line 9: y has someone walking with it; they must leave first"
        );
        assert_eq!(
            refused("lane a A\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 leave x"),
            "line 6: x is not walking with anyone"
        );
        assert_eq!(
            refused("lane a A\ntrack x X\n1 start x a\n2 join x w"),
            "line 4: track w is not declared"
        );
        assert_eq!(
            refused("lane a A\ntrack x X\ntrack y Y\n1 start x a\n2 join x y"),
            "line 5: track y has not started"
        );
        assert_eq!(
            refused(
                "lane a A\nlane b B\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 join x y\n3 move x b\n4 leave x"
            ),
            "line 9: x is not walking with anyone"
        );
        assert_eq!(
            refused(
                "lane a A\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 join x y\n3 end y\n4 leave x"
            ),
            "line 8: x is not walking with anyone"
        );
    }

    #[test]
    fn threads_moves_are_at_most_forty_units_tall() {
        let tl = parse(MOVES_EXAMPLE).expect("parses");
        let scale = Scale::new(&tl, 36.0, 900.0);
        let heights = transition_heights(&tl, &scale);
        assert!(heights.iter().any(|h| *h > 0.0));
        assert!(
            heights.iter().all(|h| h.abs() <= THREAD_MAX_SHIFT + 1e-3),
            "{heights:?}"
        );
    }

    #[test]
    fn a_range_curve_spans_exactly_its_times() {
        let tl = parse(TOGETHER_EXAMPLE).expect("parses");
        let lay = layout(&tl, 540.0, 960.0);
        let (lo, hi) = span(lay.scale.y(16.0), lay.scale.y(18.0));
        let ivo = track_index(&tl, "ivo");
        assert!(
            lay.bends[ivo]
                .iter()
                .any(|&(a, b)| (a - lo).abs() < 1e-3 && (b - hi).abs() < 1e-3),
            "{:?}",
            lay.bends[ivo]
        );
    }

    #[test]
    fn a_walker_keeps_its_gap_through_every_move_of_its_partner() {
        let tl = parse(TOGETHER_EXAMPLE).expect("parses");
        let lay = layout(&tl, 540.0, 960.0);
        let (me, ana, kid, ivo) = (
            track_index(&tl, "me"),
            track_index(&tl, "ana"),
            track_index(&tl, "kid"),
            track_index(&tl, "ivo"),
        );
        let (me_line, ana_line) = (line_of(&lay, me), line_of(&lay, ana));
        let mut t = 23.0;
        while t <= 44.0 {
            let y = lay.scale.y(t);
            let (a, m) = (x_at(&ana_line, y), x_at(&me_line, y));
            let gap = (a.expect("ana is walking") - m.expect("me is there")).abs();
            assert!(gap <= 7.5, "at {t}: {gap} apart");
            t += 0.25;
        }
        let sign = lay.scale.sign();
        let ivo_line = line_of(&lay, ivo);
        assert!(
            ivo_line
                .windows(2)
                .all(|w| (w[1][1] - w[0][1]) * sign >= -1e-3)
        );
        let kid_line = line_of(&lay, kid);
        let y40 = lay.scale.y(40.0);
        let beside = x_at(&kid_line, y40).expect("kid") - x_at(&me_line, y40).expect("me");
        assert!(
            (beside - JOIN_GAP).abs() < 1e-3,
            "kid walks {beside} from me"
        );
        let back_home = mark_at(&lay, 50.0).at;
        let kid_end = *kid_line.last().expect("kid has a line");
        assert!(
            (kid_end[0] - back_home[0]).abs() < 1e-3,
            "kid ends at its own slot, not at {}",
            kid_end[0]
        );
    }

    #[test]
    fn no_two_names_overprint_in_the_moves_example() {
        let (_, children) = threads_at(MOVES_EXAMPLE, None);
        let names = names_of(&children);
        assert!(names.len() >= 4, "{} names", names.len());
        for (i, a) in names.iter().enumerate() {
            for b in names.iter().skip(i + 1) {
                assert!(!overlaps(a, b), "{:?} and {:?} overprint", a.label, b.label);
            }
        }
    }

    #[test]
    fn a_raised_name_has_a_leader_back_to_its_head() {
        let (_, children) = threads_at(MOVES_EXAMPLE, None);
        let mut raised = 0;
        for name in names_of(&children) {
            let [nx, ny] = centre(name);
            let Some(head) = heads(&children)
                .into_iter()
                .find(|h| (centre(h)[0] - nx).abs() < 1e-3)
            else {
                continue;
            };
            if (ny - centre(head)[1]).abs() > NAME_OFFSET + 1e-3 {
                raised += 1;
                assert!(
                    children
                        .iter()
                        .any(|c| c.kind == "line" && (c.x - nx).abs() < 1e-3),
                    "{:?} is raised without a leader",
                    name.label
                );
            }
        }
        assert!(raised >= 1, "the example raises a name");
    }

    #[test]
    fn walking_heads_share_one_name_over_their_midpoint() {
        let (_, children) = threads_at(TOGETHER_EXAMPLE, None);
        let shown: Vec<&str> = children.iter().filter_map(|c| c.label.as_deref()).collect();
        assert!(shown.contains(&"Me & Ana"), "{shown:?}");
        assert!(
            !shown.contains(&"Ana") && !shown.contains(&"Me"),
            "{shown:?}"
        );
        let name = names_of(&children)
            .into_iter()
            .find(|c| c.label.as_deref() == Some("Me & Ana"))
            .expect("the shared name");
        let [nx, _] = centre(name);
        let pair = heads(&children).into_iter().map(centre).find(|a| {
            heads(&children).iter().any(|b| {
                let [bx, _] = centre(b);
                ((bx - a[0]).abs() - JOIN_GAP).abs() < 1e-3 && ((bx + a[0]) / 2.0 - nx).abs() < 1e-3
            })
        });
        assert!(
            pair.is_some(),
            "the shared name sits between two heads {JOIN_GAP} apart"
        );
    }

    #[test]
    fn during_a_replay_names_do_not_overprint_and_everything_stays_in_the_box() {
        for t in [
            5.0, 20.0, 23.0, 26.0, 30.0, 34.0, 41.0, 46.0, 51.0, 55.0, 60.0,
        ] {
            let (e, children) = threads_at(TOGETHER_EXAMPLE, Some(t));
            let names = names_of(&children);
            for (i, a) in names.iter().enumerate() {
                for b in names.iter().skip(i + 1) {
                    assert!(
                        !overlaps(a, b),
                        "at {t}: {:?} and {:?} overprint",
                        a.label,
                        b.label
                    );
                }
            }
            for child in children.iter().skip(1) {
                let (left, top) = (child.x - e.x, child.y - e.y);
                assert!(
                    left >= -0.5
                        && top >= -0.5
                        && left + child.w <= e.w + 0.5
                        && top + child.h <= e.h + 0.5,
                    "{} at {t} lies outside",
                    child.id
                );
            }
        }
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
        for (text, w, h) in [
            (EXAMPLE, 760.0, 520.0),
            (threads, 540.0, 960.0),
            (MILESTONE_EXAMPLE, 700.0, 479.0),
        ] {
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

#[cfg(test)]
pub const MILESTONE_EXAMPLE: &str = "timeline
lane home Home
lane work Work
track ana #e03131 Ana
1990 start ana home Born
2008 move ana work First job
2008 milestone ana @job First job
2016 milestone ana @lead Team lead
2020 milestone * @covid Pandemic
2025 event ana Today
";

#[cfg(test)]
mod milestone_tests {
    use super::*;
    use crate::scene::{Dash, TimelineData};

    fn element(text: &str, until: Option<f32>) -> Element {
        let mut e = Element::new("timeline", 100.0, 50.0);
        e.x = 100.0;
        e.y = 50.0;
        e.w = 700.0;
        e.h = 600.0;
        e.timeline = Some(TimelineData {
            text: text.into(),
            until,
        });
        e
    }

    fn milestones(tl: &Timeline) -> Vec<&Event> {
        tl.events
            .iter()
            .filter(|e| matches!(e.action, Action::Milestone { .. }))
            .collect()
    }

    fn ids_of(text: &str) -> Vec<String> {
        let tl = parse(text).expect("parses");
        milestones(&tl)
            .iter()
            .map(|e| e.id.clone().unwrap_or_default())
            .collect()
    }

    fn error_of(text: &str) -> String {
        parse(text).expect_err("refused")
    }

    #[test]
    fn both_milestone_forms_read_their_track_id_and_label() {
        let tl = parse(MILESTONE_EXAMPLE).unwrap();
        let marks = milestones(&tl);
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[0].action, Action::Milestone { track: Some(0) });
        assert_eq!(marks[0].id.as_deref(), Some("job"));
        assert_eq!(marks[0].label, "First job");
        assert_eq!(marks[2].action, Action::Milestone { track: None });
        assert_eq!(marks[2].id.as_deref(), Some("covid"));
        assert_eq!(marks[2].label, "Pandemic");
    }

    #[test]
    fn implicit_ids_are_slugs_and_repeats_get_a_suffix() {
        let text = "timeline
lane home Home
track ana Ana
1 start ana home
2 milestone ana Job Two
3 milestone ana Job Two
4 milestone ana @job
5 milestone ana Job
6 milestone ana
";
        assert_eq!(ids_of(text), ["job-two", "job-two-2", "job", "job-2", "m5"]);
    }

    #[test]
    fn a_repeated_explicit_id_is_an_error_naming_both_lines() {
        let text = "timeline
lane home Home
track ana Ana
1 start ana home
2 milestone ana @x
3 milestone ana @x
";
        let error = error_of(text);
        assert!(error.contains("line 6"), "{error}");
        assert!(error.contains("line 5"), "{error}");
    }

    #[test]
    fn a_milestone_needs_a_live_track_and_a_valid_id() {
        let ended = "timeline
lane home Home
track ana Ana
1 start ana home
2 end ana
3 milestone ana @x
";
        assert!(error_of(ended).contains("line 6: track ana has ended"));
        let early = "timeline
track ana Ana
1 milestone ana @x
";
        assert!(error_of(early).contains("line 3: track ana has not started"));
        let bad = "timeline
lane home Home
track ana Ana
1 start ana home
2 milestone ana @
";
        assert!(error_of(bad).starts_with("line 5:"), "{}", error_of(bad));
    }

    #[test]
    fn the_example_has_its_three_milestones_and_no_more() {
        assert_eq!(ids_of(MILESTONE_EXAMPLE), ["job", "lead", "covid"]);
    }

    #[test]
    fn marks_carry_their_ids_and_points_in_the_chart() {
        let e = element(MILESTONE_EXAMPLE, None);
        let spots = marks(&e);
        let ids: Vec<&str> = spots.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["job", "lead", "covid"]);
        assert!(spots.iter().all(|m| m.shown));
        let tl = parse(MILESTONE_EXAMPLE).unwrap();
        let lay = layout(&tl, e.w, e.h);
        let job = lay.milestones.iter().find(|m| m.id == "job").unwrap();
        assert_eq!(spots[0].point, [e.x + job.at[0], e.y + job.at[1]]);
        assert_eq!(mark_point(&e, "job"), Some(spots[0].point));
        assert_eq!(mark_point(&e, "nope"), None);
    }

    #[test]
    fn a_mark_is_not_shown_before_the_replay_reaches_it() {
        let e = element(MILESTONE_EXAMPLE, Some(2010.0));
        assert!(mark_point(&e, "job").is_some());
        assert_eq!(mark_point(&e, "lead"), None, "2016 is after 2010");
        assert!(!marks(&e).iter().find(|m| m.id == "covid").unwrap().shown);
        let early = element(MILESTONE_EXAMPLE, Some(2007.0));
        assert_eq!(mark_point(&early, "job"), None);
    }

    #[test]
    fn the_threads_style_moves_a_mark_with_the_scroll_of_its_replay() {
        let text = MILESTONE_EXAMPLE.replacen("timeline\n", "timeline\nstyle threads\n", 1);
        let e = element(&text, None);
        let tl = parse(&text).unwrap();
        let lay = layout(&tl, e.w, e.h);
        let job = lay.milestones.iter().find(|m| m.id == "job").unwrap();
        let still = mark_point(&e, "job").expect("shown when still");
        let wave = sway(&lay, &tl, 0, job.at[1]);
        assert!((still[0] - (e.x + job.at[0] + wave)).abs() < 1e-3);
        let moved = element(&text, Some(2025.0));
        let shift = follow(&lay, Some(2025.0));
        assert!(shift != 0.0, "the replay has scrolled by 2025");
        let spot = marks(&moved).into_iter().find(|m| m.id == "job").unwrap();
        assert!((spot.point[1] - (e.y + job.at[1] + shift)).abs() < 1e-3);
    }

    #[test]
    fn nearest_mark_takes_the_closest_shown_mark_within_its_radius() {
        let e = element(MILESTONE_EXAMPLE, None);
        let p = mark_point(&e, "job").unwrap();
        assert_eq!(
            nearest_mark(&e, [p[0] + 3.0, p[1]], 14.0),
            Some("job".into())
        );
        assert_eq!(nearest_mark(&e, [e.x + 5.0, e.y + 5.0], 14.0), None);
        let early = element(MILESTONE_EXAMPLE, Some(2007.0));
        assert_eq!(
            nearest_mark(&early, p, 14.0),
            None,
            "unshown marks are never chosen"
        );
    }

    #[test]
    fn a_drawing_wide_mark_points_at_the_right_end_of_its_line() {
        let e = element(MILESTONE_EXAMPLE, None);
        let tl = parse(MILESTONE_EXAMPLE).unwrap();
        let lay = layout(&tl, e.w, e.h);
        let point = mark_point(&e, "covid").unwrap();
        assert!((point[0] - (e.x + lay.plot[2])).abs() < 1e-3);
        assert!((point[1] - (e.y + lay.milestones[2].at[1])).abs() < 1e-3);
    }

    #[test]
    fn the_expanded_chart_has_diamonds_a_dashed_line_and_every_label() {
        let e = element(MILESTONE_EXAMPLE, None);
        let parts = expand(&e, None);
        let diamonds = parts.iter().filter(|p| p.kind == "diamond").count();
        assert_eq!(diamonds, 2, "one per track milestone");
        let dashed: Vec<&Element> = parts
            .iter()
            .filter(|p| p.kind == "line" && p.style.dash == Dash::Dashed)
            .collect();
        assert_eq!(dashed.len(), 1, "one drawing-wide line");
        assert_eq!(dashed[0].style.stroke, WIDE_COLOUR);
        for label in ["First job", "Team lead", "Pandemic"] {
            assert!(
                parts.iter().any(|p| p.label.as_deref() == Some(label)),
                "no label {label}"
            );
        }
    }

    #[test]
    fn threads_labels_stay_up_once_the_head_has_passed() {
        let text = MILESTONE_EXAMPLE.replacen("timeline\n", "timeline\nstyle threads\n", 1);
        let passed = expand(&element(&text, Some(2010.0)), Some(2010.0));
        let labels = |parts: &[Element]| -> Vec<String> {
            parts.iter().filter_map(|p| p.label.clone()).collect()
        };
        let seen = labels(&passed);
        assert!(seen.iter().any(|l| l == "First job"), "{seen:?}");
        assert!(!seen.iter().any(|l| l == "Team lead"), "{seen:?}");
    }
}
