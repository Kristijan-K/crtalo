//! Editing timeline source by statement: lanes, tracks and events. Every edit works on the source
//! text, so ids, colours and labels that are not named by an edit are kept as they were. Each step
//! is parsed as it is made, so a step that would not parse is refused with its number, and nothing
//! is returned for a failed list: the caller keeps the source it had.
use crate::timeline;

/// The most steps one call may make.
pub const MAX_OPS: usize = 200;

/// One change to the source. Events are named by their 1-based line in the source the edit began
/// with, so a list of steps can remove one line and change another without the numbers shifting.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    AddLane {
        id: String,
        label: String,
    },
    SetLane {
        id: String,
        label: Option<String>,
    },
    RemoveLane {
        id: String,
    },
    AddTrack {
        id: String,
        colour: Option<String>,
        label: String,
    },
    SetTrack {
        id: String,
        colour: Option<String>,
        label: Option<String>,
    },
    RemoveTrack {
        id: String,
    },
    AddEvent {
        statement: String,
    },
    SetEvent {
        line: usize,
        statement: String,
    },
    RemoveEvent {
        line: usize,
    },
}

impl Op {
    /// The name the tool and its errors use for this step.
    pub fn name(&self) -> &'static str {
        match self {
            Op::AddLane { .. } => "add_lane",
            Op::SetLane { .. } => "set_lane",
            Op::RemoveLane { .. } => "remove_lane",
            Op::AddTrack { .. } => "add_track",
            Op::SetTrack { .. } => "set_track",
            Op::RemoveTrack { .. } => "remove_track",
            Op::AddEvent { .. } => "add_event",
            Op::SetEvent { .. } => "set_event",
            Op::RemoveEvent { .. } => "remove_event",
        }
    }
}

/// One source line. \`origin\` is its 1-based line in the source the edit began with, if it had one.
#[derive(Clone, Debug)]
struct Slot {
    text: String,
    origin: Option<usize>,
}

/// What a line declares, by its first word.
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Blank,
    Header,
    Lane(String),
    Track(String),
    Event,
    /// direction and style lines.
    Setting,
}

fn kind(text: &str, first: bool) -> Kind {
    let text = text.trim();
    if text.is_empty() || text.starts_with("//") {
        return Kind::Blank;
    }
    let (word, rest) = split(text);
    if first && rest.is_empty() && word.eq_ignore_ascii_case("timeline") {
        return Kind::Header;
    }
    match word {
        "lane" => Kind::Lane(split(rest).0.to_owned()),
        "track" => Kind::Track(split(rest).0.to_owned()),
        "direction" | "style" => Kind::Setting,
        _ => Kind::Event,
    }
}

fn split(text: &str) -> (&str, &str) {
    let text = text.trim();
    match text.find(char::is_whitespace) {
        Some(i) => (&text[..i], text[i..].trim()),
        None => (text, ""),
    }
}

fn is_colour(word: &str) -> bool {
    word.strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// Refuses text that would become more than one line, or that is blank where a value is needed.
fn one_line(what: &str, text: &str) -> Result<(), String> {
    if text.contains(['\n', '\r']) {
        return Err(format!("{what} must be one line"));
    }
    Ok(())
}

/// An event statement starts with its time or range, so it cannot be read as a declaration.
fn check_statement(text: &str) -> Result<String, String> {
    one_line("a statement", text)?;
    let text = text.trim();
    if !text.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        return Err(format!(
            "a statement starts with its time, such as \"1990 start ana home Born\"; got \"{text}\""
        ));
    }
    Ok(text.to_owned())
}

/// The track colour and label that follow the id in a track line.
fn track_tail(rest: &str) -> (Option<String>, String) {
    let (word, after) = split(rest);
    if is_colour(word) {
        (Some(word.to_owned()), after.to_owned())
    } else {
        (None, rest.trim().to_owned())
    }
}

fn render(slots: &[Slot]) -> String {
    let mut out = String::new();
    for slot in slots {
        out.push_str(&slot.text);
        out.push('\n');
    }
    out
}

/// What each line declares. A blank line or comment is not content, so the header may follow one.
fn classify(slots: &[Slot]) -> Vec<Kind> {
    let mut seen = false;
    slots
        .iter()
        .map(|slot| {
            let kind = kind(&slot.text, !seen);
            if !matches!(kind, Kind::Blank) {
                seen = true;
            }
            kind
        })
        .collect()
}

/// Where a new declaration goes: after the last one of its own kind, else where the other kind
/// starts, else at the top under the header.
fn insert_point(slots: &[Slot], lane: bool) -> usize {
    let own = |k: &Kind| {
        if lane {
            matches!(k, Kind::Lane(_))
        } else {
            matches!(k, Kind::Track(_))
        }
    };
    let other = |k: &Kind| {
        if lane {
            matches!(k, Kind::Track(_))
        } else {
            matches!(k, Kind::Lane(_))
        }
    };
    let kinds = classify(slots);
    if let Some(i) = kinds.iter().rposition(own) {
        return i + 1;
    }
    if !lane && let Some(i) = kinds.iter().rposition(|k| matches!(k, Kind::Lane(_))) {
        return i + 1;
    }
    if let Some(i) = kinds.iter().position(other) {
        return i;
    }
    usize::from(matches!(kinds.first(), Some(Kind::Header)))
}

fn find(slots: &[Slot], wanted: impl Fn(&Kind) -> bool, id: &str) -> Option<usize> {
    classify(slots)
        .into_iter()
        .position(|k| wanted(&k) && matches!(&k, Kind::Lane(x) | Kind::Track(x) if x == id))
}

fn apply_one(slots: &mut Vec<Slot>, op: &Op) -> Result<(), String> {
    match op {
        Op::AddLane { id, label } => {
            if find(slots, |k| matches!(k, Kind::Lane(_)), id).is_some() {
                return Err(format!("lane {id} already exists"));
            }
            let at = insert_point(slots, true);
            let line = if label.trim().is_empty() {
                format!("lane {id}")
            } else {
                format!("lane {id} {}", label.trim())
            };
            one_line("a label", label)?;
            slots.insert(
                at,
                Slot {
                    text: line,
                    origin: None,
                },
            );
        }
        Op::SetLane { id, label } => {
            let i = find(slots, |k| matches!(k, Kind::Lane(_)), id)
                .ok_or_else(|| format!("there is no lane {id}"))?;
            let text = match label {
                Some(label) => {
                    one_line("a label", label)?;
                    if label.trim().is_empty() {
                        format!("lane {id}")
                    } else {
                        format!("lane {id} {}", label.trim())
                    }
                }
                None => slots[i].text.clone(),
            };
            slots[i].text = text;
        }
        Op::RemoveLane { id } => {
            let i = find(slots, |k| matches!(k, Kind::Lane(_)), id)
                .ok_or_else(|| format!("there is no lane {id}"))?;
            slots.remove(i);
        }
        Op::AddTrack { id, colour, label } => {
            if find(slots, |k| matches!(k, Kind::Track(_)), id).is_some() {
                return Err(format!("track {id} already exists"));
            }
            one_line("a label", label)?;
            let at = insert_point(slots, false);
            slots.insert(
                at,
                Slot {
                    text: track_line(id, colour.as_deref(), label)?,
                    origin: None,
                },
            );
        }
        Op::SetTrack { id, colour, label } => {
            let i = find(slots, |k| matches!(k, Kind::Track(_)), id)
                .ok_or_else(|| format!("there is no track {id}"))?;
            let (old_colour, old_label) = track_tail(split(split(&slots[i].text).1).1);
            let colour = colour.clone().or(old_colour);
            let label = match label {
                Some(label) => label.clone(),
                None => old_label,
            };
            slots[i].text = track_line(id, colour.as_deref(), &label)?;
        }
        Op::RemoveTrack { id } => {
            let i = find(slots, |k| matches!(k, Kind::Track(_)), id)
                .ok_or_else(|| format!("there is no track {id}"))?;
            slots.remove(i);
        }
        Op::AddEvent { statement } => {
            let text = check_statement(statement)?;
            slots.push(Slot { text, origin: None });
        }
        Op::SetEvent { line, statement } => {
            let i = event_at(slots, *line)?;
            slots[i].text = check_statement(statement)?;
        }
        Op::RemoveEvent { line } => {
            let i = event_at(slots, *line)?;
            slots.remove(i);
        }
    }
    Ok(())
}

fn track_line(id: &str, colour: Option<&str>, label: &str) -> Result<String, String> {
    one_line("a label", label)?;
    if let Some(colour) = colour
        && !is_colour(colour)
    {
        return Err(format!("colour {colour} must look like #rrggbb"));
    }
    let mut line = format!("track {id}");
    if let Some(colour) = colour {
        line.push(' ');
        line.push_str(colour);
    }
    if !label.trim().is_empty() {
        line.push(' ');
        line.push_str(label.trim());
    }
    Ok(line)
}

/// The event lines of a source, as their 1-based line and trimmed text. This is what a caller
/// lists to choose a line for `set_event` or `remove_event`.
pub fn event_lines(source: &str) -> Vec<(usize, String)> {
    let slots: Vec<Slot> = source
        .lines()
        .enumerate()
        .map(|(i, text)| Slot {
            text: text.to_owned(),
            origin: Some(i + 1),
        })
        .collect();
    classify(&slots)
        .into_iter()
        .enumerate()
        .filter_map(|(i, k)| {
            matches!(k, Kind::Event).then(|| (i + 1, slots[i].text.trim().to_owned()))
        })
        .collect()
}

/// The index of the event line that came from source line `line`. Declarations are not events.
fn event_at(slots: &[Slot], line: usize) -> Result<usize, String> {
    let i = slots
        .iter()
        .position(|s| s.origin == Some(line))
        .ok_or_else(|| format!("there is no line {line} in the source"))?;
    match classify(slots).into_iter().nth(i) {
        Some(Kind::Event) => Ok(i),
        Some(Kind::Lane(_) | Kind::Track(_)) => Err(format!(
            "line {line} declares a lane or track; use remove_lane or remove_track for a declaration"
        )),
        _ => Err(format!("line {line} is not an event")),
    }
}

/// Applies the steps in order to the source and returns the new source. Each step is parsed as it
/// is made: a step that leaves the timeline unparseable stops the call, and the error names the step
/// and the line. Nothing is returned on failure, so the caller's source stays as it was.
pub fn apply(source: &str, ops: &[Op]) -> Result<String, String> {
    if ops.is_empty() {
        return Err("give at least one step".into());
    }
    if ops.len() > MAX_OPS {
        return Err(format!("at most {MAX_OPS} steps in one call"));
    }
    let mut slots: Vec<Slot> = source
        .lines()
        .enumerate()
        .map(|(i, text)| Slot {
            text: text.to_owned(),
            origin: Some(i + 1),
        })
        .collect();
    for (n, op) in ops.iter().enumerate() {
        apply_one(&mut slots, op).map_err(|e| format!("step {} ({}): {e}", n + 1, op.name()))?;
        let text = render(&slots);
        timeline::parse(&text).map_err(|e| {
            // The parser's error starts "line N:"; quote that line so the caller can see what to fix.
            let quoted = e
                .strip_prefix("line ")
                .and_then(|rest| rest.split(':').next())
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| text.lines().nth(n.wrapping_sub(1)))
                .map(|l| format!(" (the line reads \"{}\")", l.trim()))
                .unwrap_or_default();
            format!(
                "step {} ({}) would leave the timeline invalid: {e}{quoted}",
                n + 1,
                op.name()
            )
        })?;
    }
    Ok(render(&slots))
}

/// Parses a whole new source, for the replacement form of the tool.
pub fn check(source: &str) -> Result<(), String> {
    timeline::parse(source).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "timeline\nlane home Home\nlane work Work\ntrack ana #e03131 Ana\n1990 start ana home Born\n1996 move ana work Job\n";

    #[test]
    fn adding_and_removing_lines_keeps_the_other_declarations() {
        let out = apply(
            SRC,
            &[
                Op::AddLane {
                    id: "club".into(),
                    label: "Club".into(),
                },
                Op::AddTrack {
                    id: "ivo".into(),
                    colour: Some("#1971c2".into()),
                    label: "Ivo".into(),
                },
                Op::AddEvent {
                    statement: "2000 start ivo club Joins".into(),
                },
            ],
        )
        .expect("valid");
        assert!(out.contains("lane club Club"), "{out}");
        assert!(out.contains("track ivo #1971c2 Ivo"), "{out}");
        assert!(out.contains("track ana #e03131 Ana"), "{out}");
        assert!(out.contains("1996 move ana work Job"), "{out}");
        timeline::parse(&out).expect("still parses");
    }

    #[test]
    fn set_keeps_what_is_not_given_and_events_are_named_by_source_line() {
        let out = apply(
            SRC,
            &[
                Op::SetTrack {
                    id: "ana".into(),
                    colour: None,
                    label: Some("Anna".into()),
                },
                Op::SetEvent {
                    line: 6,
                    statement: "1997 move ana home Back".into(),
                },
            ],
        )
        .expect("valid");
        assert!(out.contains("track ana #e03131 Anna"), "{out}");
        assert!(out.contains("1997 move ana home Back"), "{out}");
        assert!(!out.contains("1996 move"), "{out}");
    }

    #[test]
    fn a_step_that_breaks_the_timeline_refuses_the_whole_list() {
        // Removing the lane that the events use leaves them pointing at nothing.
        let err = apply(
            SRC,
            &[
                Op::AddTrack {
                    id: "ivo".into(),
                    colour: None,
                    label: "Ivo".into(),
                },
                Op::RemoveLane { id: "work".into() },
            ],
        )
        .unwrap_err();
        assert!(err.contains("step 2 (remove_lane)"), "{err}");
        assert!(err.contains("would leave the timeline invalid"), "{err}");
        assert!(
            err.contains("lane work") && err.contains("1996 move ana work Job"),
            "{err}"
        );
    }

    #[test]
    fn bad_input_is_named_by_step_and_nothing_is_returned() {
        assert!(
            apply(
                SRC,
                &[Op::AddLane {
                    id: "x".into(),
                    label: "a\nb".into()
                }]
            )
            .is_err()
        );
        assert!(
            apply(
                SRC,
                &[Op::AddEvent {
                    statement: "hello".into()
                }]
            )
            .is_err()
        );
        assert!(
            apply(
                SRC,
                &[Op::AddTrack {
                    id: "t".into(),
                    colour: Some("red".into()),
                    label: "T".into()
                }]
            )
            .is_err()
        );
        assert!(
            apply(SRC, &[Op::RemoveEvent { line: 1 }]).is_err(),
            "header is not an event"
        );
        assert!(
            apply(
                SRC,
                &[Op::RemoveTrack {
                    id: "nobody".into()
                }]
            )
            .is_err()
        );
        assert!(apply(SRC, &[]).is_err());
    }

    #[test]
    fn an_added_declaration_sits_with_its_own_kind() {
        let out = apply(
            SRC,
            &[Op::AddLane {
                id: "club".into(),
                label: "Club".into(),
            }],
        )
        .unwrap();
        let lane_at = out.find("lane club").unwrap();
        assert!(lane_at < out.find("track ana").unwrap(), "{out}");
    }

    #[test]
    fn a_header_after_a_comment_is_still_a_header() {
        let source =
            "// Ana's life\ntimeline\nlane home Home\ntrack ana Ana\n1990 start ana home Born\n";
        let out = apply(
            source,
            &[Op::AddLane {
                id: "work".into(),
                label: "Work".into(),
            }],
        )
        .unwrap();
        assert!(
            out.starts_with("// Ana's life\ntimeline\nlane home Home\nlane work Work\n"),
            "{out}"
        );
        let lines = event_lines(source);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, 5);
        assert!(lines[0].1.starts_with("1990 start"));
    }

    #[test]
    fn event_lines_are_the_statements_a_person_can_edit() {
        let lines = event_lines(SRC);
        assert_eq!(lines.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [5, 6]);
        assert_eq!(lines[1].1, "1996 move ana work Job");
    }
}
