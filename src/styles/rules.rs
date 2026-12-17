//! The rules pass of a style's compile (docs/next/styles.md section 3.1): a board's drawing as the Markdown the AI
//! reads. Deterministic: the same board always gives the same text. A section is a rect or frame with a heading text
//! in its top 70 units (a labelled frame uses its label); a rect or frame labelled Do or Don't collects what it holds.
use crate::scene::{Document, Element, FillStyle, Hand};
use std::cmp::Ordering;

/// How far down a section a heading text may sit.
const HEADING_ZONE: f32 = 70.0;

/// Where an element goes on the rules pass.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    /// Inside the section at this position in the section list.
    Section(usize),
    /// Inside the Do / Don't rect at this element index.
    Container(usize),
    /// Outside every section.
    Other,
    /// Not listed as itself: a section, its heading, a container, a sticky, a note, or the title and subtitle.
    Skip,
}

/// A section: the element that is its box, and the heading it is named by (a text, or a frame's label).
struct Section {
    index: usize,
    heading_at: Option<usize>,
    heading: String,
}

/// The Markdown of a board's rules pass, named `name`.
pub fn compile_board(doc: &Document, name: &str) -> String {
    let els = &doc.elements;
    let mut order: Vec<usize> = (0..els.len()).collect();
    order.sort_by(|&a, &b| reading(&els[a], &els[b]));

    let containers: Vec<usize> = order
        .iter()
        .copied()
        .filter(|&i| contained_label(&els[i]).is_some())
        .collect();
    let sections = find_sections(els, &order, &containers);
    let heading_set: Vec<usize> = sections.iter().filter_map(|s| s.heading_at).collect();

    // A note is the text in its pin's group; a sticky is a note for the AI. Both are read, never listed as items.
    let mut note_of = vec![String::new(); els.len()];
    let mut is_note = vec![false; els.len()];
    for &p in &order {
        let pin = &els[p];
        let Some(group) = pin.group.as_deref().filter(|_| pin.pin) else {
            continue;
        };
        let texts: Vec<String> = order
            .iter()
            .copied()
            .filter(|&j| {
                j != p
                    && !els[j].pin
                    && els[j].kind == "text"
                    && els[j].group.as_deref() == Some(group)
            })
            .map(|j| {
                is_note[j] = true;
                label_of(&els[j]).unwrap_or_default()
            })
            .filter(|t| !t.is_empty())
            .collect();
        note_of[p] = texts.join(" ");
    }

    let mut role = vec![Role::Other; els.len()];
    for &j in &order {
        let e = &els[j];
        role[j] = if containers.contains(&j)
            || sections.iter().any(|s| s.index == j)
            || heading_set.contains(&j)
            || e.kind == "sticky"
            || is_note[j]
        {
            Role::Skip
        } else if let Some(&c) = containers.iter().find(|&&c| inside(centre(e), &els[c])) {
            Role::Container(c)
        } else if let Some(s) = smallest_section(els, &sections, j) {
            Role::Section(s)
        } else {
            Role::Other
        };
    }

    // The first two texts outside every section are the board's title and its subtitle: neither is listed.
    let outside_texts: Vec<usize> = order
        .iter()
        .copied()
        .filter(|&j| role[j] == Role::Other && els[j].kind == "text" && !els[j].pin)
        .collect();
    let subtitle = outside_texts.get(1).copied();
    for &j in outside_texts.iter().take(2) {
        role[j] = Role::Skip;
    }

    // The specimen each pin is on: the nearest element in its section that is not a pin or otherwise skipped.
    let mut specimen = vec![None; els.len()];
    for &p in &order {
        if !els[p].pin {
            continue;
        }
        let place = role[p];
        specimen[p] = order
            .iter()
            .copied()
            .filter(|&j| role[j] == place && !els[j].pin && j != p)
            .min_by(|&a, &b| {
                distance(centre(&els[a]), centre(&els[p]))
                    .total_cmp(&distance(centre(&els[b]), centre(&els[p])))
            });
    }
    let named: Vec<usize> = specimen.iter().flatten().copied().collect();

    let lines = |place: Role| -> Vec<String> {
        let mut out = Vec::new();
        for &p in order.iter().filter(|&&p| role[p] == place && els[p].pin) {
            let mut line = format!("- Pin {}", label_of(&els[p]).unwrap_or_default());
            if !note_of[p].is_empty() {
                line.push_str(": ");
                line.push_str(&note_of[p]);
            }
            if let Some(s) = specimen[p] {
                line.push_str(&format!(" (on {})", describe(&els[s])));
            }
            out.push(line);
        }
        for &j in order
            .iter()
            .filter(|&&j| role[j] == place && els[j].kind == "text" && !els[j].pin)
        {
            if let Some(text) = label_of(&els[j]) {
                out.push(format!("- {text}"));
            }
        }
        for &j in order
            .iter()
            .filter(|&&j| role[j] == place && !els[j].pin && els[j].kind != "text")
        {
            if !named.contains(&j) {
                out.push(format!("- Example: {}", describe(&els[j])));
            }
        }
        out
    };

    let summary = order
        .iter()
        .copied()
        .find(|&j| els[j].kind == "sticky" && label_of(&els[j]).is_some())
        .and_then(|j| label_of(&els[j]))
        .or_else(|| subtitle.and_then(|j| label_of(&els[j])))
        .unwrap_or_default();
    let name = one_line(name);
    let mut out =
        format!("---\nname: {name}\nsummary: {summary}\ncompiled_by: rules\n---\n\n# {name}\n");

    for (position, section) in sections.iter().enumerate() {
        out.push_str(&format!("\n## {}\n", section.heading));
        for line in lines(Role::Section(position)) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    block(&mut out, "Other", &lines(Role::Other));
    let notes: Vec<String> = order
        .iter()
        .copied()
        .filter(|&j| els[j].kind == "sticky")
        .filter_map(|j| label_of(&els[j]))
        .map(|text| format!("- {text}"))
        .collect();
    block(&mut out, "Notes for AI", &notes);
    for heading in ["Do", "Don't"] {
        let role_of = &role;
        let items: Vec<String> = containers
            .iter()
            .filter(|&&c| contained_label(&els[c]) == Some(heading))
            .flat_map(|&c| {
                order
                    .iter()
                    .copied()
                    .filter(move |&j| role_of[j] == Role::Container(c))
                    .filter_map(|j| match els[j].kind.as_str() {
                        "text" => label_of(&els[j]).map(|t| format!("- {t}")),
                        _ => Some(format!("- {}", describe(&els[j]))),
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        block(&mut out, heading, &items);
    }
    out
}

/// Appends a "## heading" block when it has any lines.
fn block(out: &mut String, heading: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    out.push_str(&format!("\n## {heading}\n"));
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
}

/// The sections of a board, in reading order: rects and frames that hold another element and are named by a
/// heading text in their top 70 units (a labelled frame is named by its label). Do and Don't rects are not sections.
fn find_sections(els: &[Element], order: &[usize], containers: &[usize]) -> Vec<Section> {
    let mut sections = Vec::new();
    for &i in order {
        let e = &els[i];
        if !matches!(e.kind.as_str(), "rect" | "frame") || containers.contains(&i) {
            continue;
        }
        let (heading_at, heading) = if e.kind == "frame" && label_of(e).is_some() {
            (None, label_of(e).unwrap_or_default())
        } else {
            match heading_of(els, order, i) {
                Some(h) => match label_of(&els[h]) {
                    Some(text) => (Some(h), text),
                    None => continue,
                },
                None => continue,
            }
        };
        let holds_other = order
            .iter()
            .any(|&j| j != i && Some(j) != heading_at && inside(centre(&els[j]), e));
        if holds_other {
            sections.push(Section {
                index: i,
                heading_at,
                heading,
            });
        }
    }
    sections
}

/// The first text that lies inside the top of section i, in reading order.
fn heading_of(els: &[Element], order: &[usize], i: usize) -> Option<usize> {
    let s = &els[i];
    order.iter().copied().find(|&j| {
        let t = &els[j];
        j != i
            && t.kind == "text"
            && t.x >= s.x
            && t.x + t.w <= s.x + s.w
            && t.y >= s.y
            && t.y + t.h <= s.y + HEADING_ZONE
    })
}

/// The position of the smallest section whose box holds element j's centre.
fn smallest_section(els: &[Element], sections: &[Section], j: usize) -> Option<usize> {
    let point = centre(&els[j]);
    sections
        .iter()
        .enumerate()
        .filter(|(_, s)| s.index != j && inside(point, &els[s.index]))
        .min_by(|(_, a), (_, b)| area(&els[a.index]).total_cmp(&area(&els[b.index])))
        .map(|(position, _)| position)
}

/// Do or Don't for a rect or frame with that label; None for anything else.
fn contained_label(e: &Element) -> Option<&'static str> {
    if !matches!(e.kind.as_str(), "rect" | "frame") {
        return None;
    }
    let label = label_of(e)?.to_lowercase().replace('’', "'");
    match label.as_str() {
        "do" => Some("Do"),
        "don't" | "dont" | "do not" => Some("Don't"),
        _ => None,
    }
}

/// The element's label as one line, or None when it has none.
fn label_of(e: &Element) -> Option<String> {
    let text = one_line(e.label.as_deref().unwrap_or(""));
    (!text.is_empty()).then_some(text)
}

/// Text with every run of whitespace (a line break included) as one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A short, factual line for an element: kind, then its stroke, fill and text settings that are set.
fn describe(e: &Element) -> String {
    let s = &e.style;
    let mut parts = vec![e.kind.clone()];
    match e.kind.as_str() {
        "freehand" => {
            parts.push(format!(
                "brush {}",
                e.brush.unwrap_or_default().as_offered().name()
            ));
            parts.push(s.stroke.clone());
            parts.push(format!("size {}", s.stroke_width));
            if e.closed && has_fill(&s.fill) {
                parts.push(format!("fill {}", s.fill));
                if s.fill_style != FillStyle::Solid {
                    parts.push(format!("fill style {}", s.fill_style.name()));
                }
            }
        }
        "text" => {
            if let Some(size) = s.font_size {
                parts.push(format!("font {size}"));
            }
            if let Some(text) = label_of(e) {
                parts.push(format!("\"{text}\""));
            }
        }
        "arrow" | "line" => {
            parts.push(format!("route {}", s.route.name()));
            parts.push(s.dash.name().to_owned());
        }
        "image" => {}
        _ => {
            parts.push(s.stroke.clone());
            parts.push(if has_fill(&s.fill) {
                format!("fill {}", s.fill)
            } else {
                "no fill".to_owned()
            });
            if let Some(colour) = &s.text_color {
                parts.push(format!("text {colour}"));
            }
            if let Some(size) = s.font_size {
                parts.push(format!("font {size}"));
            }
            if let Some(hand) = e.hand.filter(|hand| *hand != Hand::Clean) {
                parts.push(format!("hand {}", hand.name()));
            }
            if let Some(text) = label_of(e) {
                parts.push(format!("\"{text}\""));
            }
        }
    }
    parts.join(", ")
}

fn has_fill(fill: &str) -> bool {
    !matches!(fill.trim(), "" | "transparent" | "none")
}

fn reading(a: &Element, b: &Element) -> Ordering {
    a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
}

fn centre(e: &Element) -> (f32, f32) {
    (e.x + e.w / 2.0, e.y + e.h / 2.0)
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

fn area(e: &Element) -> f32 {
    e.w * e.h
}

fn inside(point: (f32, f32), e: &Element) -> bool {
    point.0 >= e.x && point.0 <= e.x + e.w && point.1 >= e.y && point.1 <= e.y + e.h
}
