//! Text out for diagram blocks and loose shapes: printing Mermaid and D2 source, copying the
//! selection's source, replacing loose shapes with a block, and the read-only
//! `canvas.diagram_source` function.
use super::{Model, parse};
use crate::canvas_api::args::{Field, Object, Problems};
use crate::canvas_api::{Draft, Host, ToolResult};
use crate::import::graph::Graph;
use crate::import::mermaid::sequence::{Event, Message, Sequence};
use crate::scene::{Author, DiagramData, DiagramLang, Element};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Prints a parsed model in `lang`: Mermaid flowchart/state/class/ER/sequence/chart source, or
/// D2 source for graph and sequence models.
pub fn print(model: &Model, lang: DiagramLang) -> Result<String, String> {
    match (model, lang) {
        (Model::Graph(graph), DiagramLang::Mermaid) => Ok(print_mermaid(graph)),
        (Model::Graph(graph), DiagramLang::D2) => Ok(print_d2(graph)),
        (Model::Sequence(sequence), DiagramLang::Mermaid) => Ok(print_sequence_mermaid(sequence)),
        (Model::Sequence(sequence), DiagramLang::D2) => Ok(print_sequence_d2(sequence)),
        (Model::Chart(dsl), DiagramLang::Mermaid) => print_chart_mermaid(dsl),
        (Model::Chart(_), DiagramLang::D2) => {
            Err("a chart block cannot be written as D2; convert it to Mermaid instead".into())
        }
    }
}

/// Prints a graph as Mermaid source.
pub fn print_mermaid(graph: &Graph) -> String {
    crate::import::to_mermaid::print_graph(graph)
}

/// Prints a graph as D2 source.
pub fn print_d2(graph: &Graph) -> String {
    crate::import::to_d2::print_graph(graph)
}

fn esc(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('\n', "<br/>")
    )
}

fn esc_plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('\n', "<br/>")
}

fn seq_person_key(id: &str) -> String {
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

fn message_arrow(m: &Message) -> &'static str {
    if m.both {
        if m.dashed { "<<-->>" } else { "<<->>" }
    } else if m.head == crate::scene::Arrowhead::None {
        if m.dashed { "-->" } else { "->" }
    } else if m.head == crate::scene::Arrowhead::Bar {
        if m.dashed { "--x" } else { "-x" }
    } else if m.dashed {
        "-->>"
    } else {
        "->>"
    }
}

fn print_sequence_mermaid(s: &Sequence) -> String {
    let mut out = String::from("sequenceDiagram\n");
    if let Some(title) = &s.title
        && !title.is_empty()
    {
        out.push_str(&format!("title {}\n", esc_plain(title)));
    }
    let mut current_group: Option<usize> = None;
    for (i, person) in s.people.iter().enumerate() {
        let group = person.group.filter(|&g| g < s.groups.len());
        if group != current_group {
            if current_group.is_some() {
                out.push_str("end\n");
            }
            if let Some(g) = group {
                let (title, color) = &s.groups[g];
                match color {
                    Some(color) if !color.is_empty() => {
                        out.push_str(&format!("box {} {}\n", color, title))
                    }
                    _ => out.push_str(&format!("box {}\n", title)),
                }
            }
            current_group = group;
        }
        let id = seq_person_key(&person.id);
        let label = esc_plain(&person.label);
        if person.actor {
            out.push_str(&format!("actor {id} as {label}\n"));
        } else {
            out.push_str(&format!("participant {id} as {label}\n"));
        }
        let _ = i;
    }
    if current_group.is_some() {
        out.push_str("end\n");
    }
    let person_id = |v: usize| -> String {
        s.people
            .get(v)
            .map(|p| seq_person_key(&p.id))
            .unwrap_or_else(|| format!("p{v}"))
    };
    for event in &s.events {
        match event {
            Event::Message(m) => {
                let from = person_id(m.from);
                let mut to = person_id(m.to);
                if m.activate {
                    to.insert(0, '+');
                } else if m.deactivate {
                    to.insert(0, '-');
                }
                let arrow = message_arrow(m);
                if m.text.is_empty() {
                    out.push_str(&format!("{from}{arrow}{to}\n"));
                } else {
                    out.push_str(&format!("{from}{arrow}{to}: {}\n", esc_plain(&m.text)));
                }
            }
            Event::Note {
                first,
                last,
                side,
                text,
            } => {
                let place = match side {
                    -1 => "left of",
                    1 => "right of",
                    _ => "over",
                };
                let names = if first == last {
                    person_id(*first)
                } else {
                    format!("{},{}", person_id(*first), person_id(*last))
                };
                out.push_str(&format!("note {place} {names}: {}\n", esc_plain(text)));
            }
            Event::Activate(v) => out.push_str(&format!("activate {}\n", person_id(*v))),
            Event::Deactivate(v) => out.push_str(&format!("deactivate {}\n", person_id(*v))),
            Event::Create(v) => {
                let mark = if s.people.get(*v).is_some_and(|p| p.actor) {
                    "actor"
                } else {
                    "participant"
                };
                let label = s
                    .people
                    .get(*v)
                    .map(|p| esc_plain(&p.label))
                    .unwrap_or_default();
                out.push_str(&format!("create {mark} {} as {label}\n", person_id(*v)));
            }
            Event::Destroy(v) => out.push_str(&format!("destroy {}\n", person_id(*v))),
            Event::Open { kind, text, fill } => {
                if kind.is_empty() {
                    match fill {
                        Some(color) if !color.is_empty() => {
                            out.push_str(&format!("rect {color}\n"))
                        }
                        _ => out.push_str("rect\n"),
                    }
                } else if text.is_empty() {
                    out.push_str(&format!("{kind}\n"));
                } else {
                    out.push_str(&format!("{kind} {}\n", esc_plain(text)));
                }
            }
            Event::Else(text) => {
                if text.is_empty() {
                    out.push_str("else\n");
                } else {
                    out.push_str(&format!("else {}\n", esc_plain(text)));
                }
            }
            Event::End => out.push_str("end\n"),
        }
    }
    out
}

fn d2_text(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\t', "\\t")
    )
}

fn d2_seq_person(id: &str) -> String {
    if !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        && !id.contains("--")
    {
        id.to_owned()
    } else {
        d2_text(id)
    }
}

fn print_sequence_d2(s: &Sequence) -> String {
    let mut out = String::from("shape: sequence_diagram\n");
    if let Some(title) = &s.title
        && !title.is_empty()
    {
        out.push_str(&format!("title: {}\n", d2_text(title)));
    }
    for person in &s.people {
        out.push_str(&format!(
            "{}: {}\n",
            d2_seq_person(&person.id),
            d2_text(&person.label)
        ));
    }
    for event in &s.events {
        let Event::Message(m) = event else {
            continue;
        };
        let from = d2_seq_person(s.people.get(m.from).map(|p| p.id.as_str()).unwrap_or(""));
        let to = d2_seq_person(s.people.get(m.to).map(|p| p.id.as_str()).unwrap_or(""));
        let op = if m.both {
            "<->"
        } else if m.head == crate::scene::Arrowhead::None {
            "--"
        } else {
            "->"
        };
        if m.text.is_empty() {
            out.push_str(&format!("{from} {op} {to}\n"));
        } else {
            out.push_str(&format!("{from} {op} {to}: {}\n", d2_text(&m.text)));
        }
    }
    out
}

fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        "0".into()
    } else if v.fract().abs() < 1e-9 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn print_chart_mermaid(dsl: &str) -> Result<String, String> {
    let chart = crate::chart::parse(dsl).map_err(|e| format!("chart source: {e}"))?;
    if chart.kind.is_pie() {
        let mut out = String::from("pie");
        if let Some(title) = &chart.title
            && !title.is_empty()
        {
            out.push_str(&format!(" title {}", title.replace('"', "'")));
        }
        out.push('\n');
        let values = chart
            .series
            .first()
            .map(|s| s.values.as_slice())
            .unwrap_or(&[]);
        for (i, category) in chart.categories.iter().enumerate() {
            let value = values.get(i).and_then(|v| *v).unwrap_or(0.0);
            out.push_str(&format!(
                "  \"{}\" : {}\n",
                category.replace('"', "'"),
                fmt_num(value)
            ));
        }
        return Ok(out);
    }
    if !matches!(
        chart.kind,
        crate::chart::Kind::Bar | crate::chart::Kind::Line | crate::chart::Kind::Area
    ) {
        return Err(format!(
            "a {} chart cannot be written as Mermaid; use a Mermaid pie or xychart block",
            chart.kind.name()
        ));
    }
    let mut out = String::from("xychart-beta");
    if chart.horizontal {
        out.push_str(" horizontal");
    }
    out.push('\n');
    if let Some(title) = &chart.title
        && !title.is_empty()
    {
        out.push_str(&format!("  title {}\n", esc(title)));
    }
    if !chart.categories.is_empty() {
        let cats: Vec<String> = chart.categories.iter().map(|c| esc(c)).collect();
        if let Some(x_title) = &chart.x.title
            && !x_title.is_empty()
        {
            out.push_str(&format!(
                "  x-axis {} [{}]\n",
                esc(x_title),
                cats.join(", ")
            ));
        } else {
            out.push_str(&format!("  x-axis [{}]\n", cats.join(", ")));
        }
    }
    if chart.y.title.is_some() || chart.y.min.is_some() || chart.y.max.is_some() {
        let title = chart
            .y
            .title
            .as_deref()
            .filter(|t| !t.is_empty())
            .map(esc)
            .unwrap_or_default();
        let range = match (chart.y.min, chart.y.max) {
            (Some(lo), Some(hi)) => format!(" {} --> {}", fmt_num(lo), fmt_num(hi)),
            (Some(lo), None) => format!(" {} -->", fmt_num(lo)),
            (None, Some(hi)) => format!(" --> {}", fmt_num(hi)),
            (None, None) => String::new(),
        };
        if title.is_empty() {
            out.push_str(&format!("  y-axis{}\n", range));
        } else {
            out.push_str(&format!("  y-axis {title}{range}\n"));
        }
    }
    for (i, series) in chart.series.iter().enumerate() {
        let is_line = series.name.starts_with("Line")
            || chart.kind == crate::chart::Kind::Line
            || chart
                .styles
                .iter()
                .find(|st| st.name == series.name)
                .and_then(|st| st.trace.as_deref())
                == Some("line")
            || (chart.kind == crate::chart::Kind::Line && i == 0);
        let word = if is_line { "line" } else { "bar" };
        let values: Vec<String> = series
            .values
            .iter()
            .map(|v| v.map(fmt_num).unwrap_or_default())
            .collect();
        out.push_str(&format!("  {word} [{}]\n", values.join(", ")));
    }
    Ok(out)
}

fn single_block(element: &Element) -> Option<(&DiagramData, DiagramLang, &str)> {
    let data = element.diagram.as_ref()?;
    Some((data, data.lang, data.text.as_str()))
}

/// The printed text and warnings for a set of elements in `lang`.
pub(crate) fn source_for(
    elements: &[Element],
    lang: Option<DiagramLang>,
) -> Result<(String, Vec<String>), String> {
    if elements.is_empty() {
        return Err("no elements given".into());
    }
    if elements.len() == 1
        && let Some(data) = elements[0].uml_sequence.as_ref()
    {
        let target = lang.unwrap_or(DiagramLang::Mermaid);
        return match target {
            DiagramLang::Mermaid => Ok((data.text.clone(), Vec::new())),
            DiagramLang::D2 => Ok((crate::import::to_d2::convert(elements), Vec::new())),
        };
    }
    if elements.len() == 1
        && let Some((data, own_lang, text)) = single_block(&elements[0])
    {
        let target = lang.unwrap_or(own_lang);
        let (model, warnings) = parse(own_lang, text).map_err(|e| e.full())?;
        if target == own_lang {
            return Ok((data.text.clone(), warnings));
        }
        let printed = print(&model, target)?;
        return Ok((printed, warnings));
    }
    if elements.iter().any(|e| e.diagram.is_some()) {
        return Err(
            "select loose shapes, or one diagram block; a block cannot be mixed with other shapes"
                .into(),
        );
    }
    let target = lang.unwrap_or(DiagramLang::Mermaid);
    let extracted = crate::import::to_mermaid::extract(elements);
    if extracted.graph.nodes.is_empty() {
        return Err("no labelled shapes in the selection to print as a diagram".into());
    }
    let text = match target {
        DiagramLang::Mermaid => print_mermaid(&extracted.graph),
        DiagramLang::D2 => print_d2(&extracted.graph),
    };
    Ok((text, extracted.warnings))
}

/// Whether a selection can be copied as diagram source, with the reason when it cannot.
pub(crate) fn can_copy_as(s: &crate::app::AppState) -> Result<(), String> {
    if s.selected.is_empty() {
        return Err("Nothing selected".into());
    }
    let elements: Vec<&Element> = s
        .store
        .document
        .elements
        .iter()
        .filter(|e| s.selected.contains(&e.id))
        .collect();
    if elements.iter().any(|e| e.locked) {
        return Err("Unlock the selection first".into());
    }
    if elements.len() == 1 && (elements[0].diagram.is_some() || elements[0].uml_sequence.is_some())
    {
        return Ok(());
    }
    if elements.iter().any(|e| e.diagram.is_some()) {
        return Err("Select one diagram block, or loose shapes".into());
    }
    let owned: Vec<Element> = elements.iter().map(|e| (*e).clone()).collect();
    let extracted = crate::import::to_mermaid::extract(&owned);
    if extracted.graph.nodes.is_empty() {
        return Err("Select labelled shapes or a diagram block".into());
    }
    Ok(())
}

/// Whether the current selection can become one diagram block, with the reason when it cannot.
pub(crate) fn can_make_block(s: &crate::app::AppState) -> Result<(), String> {
    if s.selected.is_empty() {
        return Err("Nothing selected".into());
    }
    let elements: Vec<&Element> = s
        .store
        .document
        .elements
        .iter()
        .filter(|e| s.selected.contains(&e.id))
        .collect();
    if elements.iter().any(|e| e.locked) {
        return Err("Unlock the selection first".into());
    }
    if elements.iter().any(|e| e.diagram.is_some()) {
        return Err("The selection already contains a diagram block".into());
    }
    let ids: std::collections::HashSet<&str> = elements.iter().map(|e| e.id.as_str()).collect();
    let mut shapes = 0;
    for e in &elements {
        match e.kind.as_str() {
            "rect" | "ellipse" | "diamond" | "sticky" | "table" | "uml_class" => {
                let labelled = e.label.as_deref().is_some_and(|l| !l.is_empty())
                    || e.table
                        .as_ref()
                        .and_then(|t| t.rows.first()?.first())
                        .is_some_and(|l| !l.is_empty())
                    || e.uml_class
                        .as_ref()
                        .is_some_and(|data| !data.name.trim().is_empty());
                if !labelled {
                    return Err(format!("Shape {} needs a label to be a diagram node", e.id));
                }
                shapes += 1;
            }
            "arrow" => {
                let bound = e.bindings.as_ref().is_some_and(|b| {
                    b.start_id.as_deref().is_some_and(|id| ids.contains(id))
                        && b.end_id.as_deref().is_some_and(|id| ids.contains(id))
                });
                if !bound {
                    return Err(format!(
                        "Arrow {} must bind two selected shapes to become a diagram edge",
                        e.id
                    ));
                }
            }
            other => {
                return Err(format!(
                    "{} ({}) cannot become part of a diagram block",
                    e.id, other
                ));
            }
        }
    }
    if shapes == 0 {
        return Err("Select shapes to make a diagram block".into());
    }
    Ok(())
}

/// Replaces the selected loose shapes with one editable diagram block holding their Mermaid
/// source, with each node's original centre stored in `placed` as a fraction of the block box.
pub(crate) fn make_block_from_selection(s: &mut crate::app::AppState, lang: DiagramLang) -> bool {
    if can_make_block(s).is_err() || s.modal != crate::app::Modal::None {
        return false;
    }
    let current = s.store.document.clone();
    let selected: Vec<&Element> = current
        .elements
        .iter()
        .filter(|e| s.selected.contains(&e.id))
        .collect();
    if selected.is_empty() {
        return false;
    }
    let first_index = current
        .elements
        .iter()
        .position(|e| s.selected.contains(&e.id))
        .unwrap_or(0);
    let min = |f: fn(&Element) -> f32| -> f32 {
        selected.iter().map(|e| f(e)).fold(f32::INFINITY, f32::min)
    };
    let max = |f: fn(&Element) -> f32| -> f32 {
        selected
            .iter()
            .map(|e| f(e))
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let x = min(|e| e.x);
    let y = min(|e| e.y);
    let right = max(|e| e.x + e.w);
    let bottom = max(|e| e.y + e.h);
    let w = (right - x).max(1.0);
    let h = (bottom - y).max(1.0);
    let owned: Vec<Element> = selected.iter().map(|e| (*e).clone()).collect();
    let extracted = crate::import::to_mermaid::extract(&owned);
    let text = match lang {
        DiagramLang::Mermaid => print_mermaid(&extracted.graph),
        DiagramLang::D2 => print_d2(&extracted.graph),
    };
    let mut placed = BTreeMap::new();
    for (node_index, node) in extracted.graph.nodes.iter().enumerate() {
        let Some(element_id) = extracted.element_ids.get(node_index) else {
            continue;
        };
        let Some(source) = owned.iter().find(|e| &e.id == element_id) else {
            continue;
        };
        let cx = (source.x + source.w / 2.0 - x) / w;
        let cy = (source.y + source.h / 2.0 - y) / h;
        placed.insert(node.id.clone(), [cx.clamp(-1.0, 2.0), cy.clamp(-1.0, 2.0)]);
    }
    let mut block = Element::new("diagram", x, y);
    block.id = format!("el_{}", uuid::Uuid::new_v4().simple());
    block.w = w;
    block.h = h;
    block.label = None;
    block.author = Some(Author::User);
    block.hand = selected.first().and_then(|e| e.hand);
    block.diagram = Some(DiagramData {
        lang,
        text,
        placed,
        direction: None,
        reveal: None,
    });
    let selected_ids: std::collections::HashSet<String> =
        selected.iter().map(|e| e.id.clone()).collect();
    let deleted: std::collections::HashSet<&str> =
        selected_ids.iter().map(String::as_str).collect();
    if let Err(error) = crate::chart_source::check_unlinks(&current, &deleted) {
        s.error = Some(error);
        return false;
    }
    let mut next = current.clone();
    next.elements.retain(|e| !selected_ids.contains(&e.id));
    for element in &mut next.elements {
        if let Err(error) = crate::scene::detach_deleted(&current, element, &deleted) {
            s.error = Some(error);
            return false;
        }
    }
    next.elements
        .insert(first_index.min(next.elements.len()), block.clone());
    if let Err(error) = next.validate() {
        s.error = Some(format!("Diagram block could not be made: {error}"));
        return false;
    }
    if !s.commit(next) {
        return false;
    }
    s.selected = vec![block.id];
    s.tool = crate::app::Tool::Select;
    s.status = "Diagram block made".into();
    true
}

/// Copy-as text for the current selection, or an error the command palette can show.
pub(crate) fn copy_selection_as(
    s: &mut crate::app::AppState,
    lang: DiagramLang,
    tx: &mut rune::Tx,
) -> Result<String, String> {
    if let Err(reason) = can_copy_as(s) {
        s.error = Some(reason.clone());
        return Err(reason);
    }
    let elements: Vec<Element> = s
        .store
        .document
        .elements
        .iter()
        .filter(|e| s.selected.contains(&e.id))
        .cloned()
        .collect();
    let (text, warnings) = match source_for(&elements, Some(lang)) {
        Ok(found) => found,
        Err(error) => {
            s.error = Some(error.clone());
            return Err(error);
        }
    };
    tx.copy_rich(rune::ClipboardContent::new(text.clone()));
    let name = match lang {
        DiagramLang::Mermaid => "Mermaid",
        DiagramLang::D2 => "D2",
    };
    let mut status = format!("Copied as {name}");
    if !warnings.is_empty() {
        status.push_str(&format!(" ({} warnings)", warnings.len()));
    }
    s.status = status;
    s.error = None;
    Ok(text)
}

pub(crate) fn copy_as_mermaid(s: &mut crate::app::AppState, tx: &mut rune::Tx) {
    let _ = copy_selection_as(s, DiagramLang::Mermaid, tx);
}

pub(crate) fn copy_as_d2(s: &mut crate::app::AppState, tx: &mut rune::Tx) {
    let _ = copy_selection_as(s, DiagramLang::D2, tx);
}

const FIELDS: &[Field] = &[
    ("id", &["element_id"]),
    ("ids", &["elements"]),
    ("lang", &["language"]),
];

/// `canvas.diagram_source({ids | id, lang})`: read-only text out of a diagram block or loose
/// shapes, without spending a revision.
pub(crate) fn diagram_source(
    draft: &mut Draft,
    arguments: &Value,
    _host: &mut dyn Host,
) -> Result<ToolResult, Problems> {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let id = call.id("id", &mut problems);
    let ids = call.strings("ids", 500, &mut problems);
    let lang = call.one_of(
        "lang",
        DiagramLang::NAMES,
        DiagramLang::parse,
        &[],
        &mut problems,
    );
    if id.is_some() && !ids.is_empty() {
        problems.add("arguments", "give id or ids, not both");
    }
    if id.is_none() && ids.is_empty() {
        problems.add("arguments", "give id or ids");
    }
    problems.check()?;
    let (names, path) = match (id, ids) {
        (Some(id), _) => (vec![id], "id"),
        (None, ids) => (ids, "ids"),
    };
    let mut problems = Problems::default();
    let resolved = draft.resolve(&names, path, &mut problems);
    if !problems.is_empty() {
        return Err(problems);
    }
    if resolved.is_empty() {
        return Err(Problems::one(path, "no elements selected"));
    }
    let selected: std::collections::HashSet<&str> = resolved.iter().map(String::as_str).collect();
    let elements: Vec<Element> = draft
        .document
        .elements
        .iter()
        .filter(|e| selected.contains(e.id.as_str()))
        .cloned()
        .collect();
    match source_for(&elements, lang) {
        Ok((text, warnings)) => Ok(ToolResult::ok(json!({"text": text, "warnings": warnings}))),
        Err(error) => Err(Problems::one("source", error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: &str, lang: DiagramLang, text: &str) -> Element {
        let mut e = Element::new("diagram", 100.0, 80.0);
        e.id = id.into();
        if let Some(d) = e.diagram.as_mut() {
            d.lang = lang;
            d.text = text.into();
        }
        e
    }

    #[test]
    fn printers_round_trip_every_mermaid_graph_family() {
        for (name, source) in [
            (
                "flowchart",
                "flowchart LR\n  title Sign in\n  Auth[Sign in] --> API[API]\n  API --> DB[(Database)]\n",
            ),
            (
                "er",
                "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  CUSTOMER {\n    string id PK\n  }\n  ORDER {\n    string customer_id FK\n  }\n",
            ),
            (
                "class",
                "classDiagram\n  class Animal {\n    +String name\n    +speak()\n  }\n  Animal <|-- Duck : is a\n",
            ),
            (
                "state",
                "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Busy : go\n  Busy --> [*]\n",
            ),
            (
                "sequence",
                "sequenceDiagram\n  participant U as User\n  participant A as API\n  U->>A: GET /x\n  A-->>U: 200\n",
            ),
            ("pie", "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85\n"),
            (
                "xy",
                "xychart-beta\n  title \"Sales\"\n  x-axis [jan, feb, mar]\n  bar [5, 6, 7]\n",
            ),
        ] {
            let (own, _) = crate::diagram::parse(DiagramLang::Mermaid, source).unwrap();
            let printed =
                print(&own, DiagramLang::Mermaid).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (back, _) = crate::diagram::parse(DiagramLang::Mermaid, &printed)
                .unwrap_or_else(|e| panic!("{name}: {e}\n{printed}"));
            match (&own, &back) {
                (Model::Graph(a), Model::Graph(b)) => {
                    let norm = |g: &Graph| {
                        let mut nodes: Vec<String> = g
                            .nodes
                            .iter()
                            .map(|n| format!("{}|{}|{:?}", n.id, n.label, n.shape))
                            .collect();
                        nodes.sort();
                        let mut edges: Vec<String> = g
                            .edges
                            .iter()
                            .map(|e| {
                                format!(
                                    "{}|{}|{}|{:?}|{:?}",
                                    g.nodes[e.from].label,
                                    g.nodes[e.to].label,
                                    e.label.clone().unwrap_or_default(),
                                    e.start,
                                    e.end
                                )
                            })
                            .collect();
                        edges.sort();
                        (nodes, edges, g.direction)
                    };
                    assert_eq!(norm(b), norm(a), "{name}\n{printed}");
                }
                (Model::Sequence(a), Model::Sequence(b)) => {
                    assert_eq!(b.people.len(), a.people.len(), "{name}\n{printed}");
                    assert_eq!(
                        b.people
                            .iter()
                            .map(|p| (&p.id, &p.label))
                            .collect::<Vec<_>>(),
                        a.people
                            .iter()
                            .map(|p| (&p.id, &p.label))
                            .collect::<Vec<_>>(),
                        "{name}\n{printed}"
                    );
                    let messages = |s: &Sequence| -> Vec<(usize, usize, String, bool)> {
                        s.events
                            .iter()
                            .filter_map(|e| match e {
                                Event::Message(m) => Some((m.from, m.to, m.text.clone(), m.dashed)),
                                _ => None,
                            })
                            .collect()
                    };
                    assert_eq!(messages(b), messages(a), "{name}\n{printed}");
                }
                (Model::Chart(_), Model::Chart(_)) => {}
                _ => panic!("{name}: model family changed\n{printed}"),
            }
        }
    }

    #[test]
    fn state_and_class_notes_namespaces_and_composites_round_trip() {
        for source in [
            "stateDiagram-v2\n  [*] --> First\n  state First {\n    [*] --> second\n    second --> [*]\n  }\n  First --> Done\n  note right of Done : short\n",
            "classDiagram\n  namespace Core {\n    class A {\n      +x int\n    }\n    class B\n  }\n  note for A \"careful\"\n  B --> A : uses\n",
        ] {
            let (own, _) = crate::diagram::parse(DiagramLang::Mermaid, source).unwrap();
            let printed = print(&own, DiagramLang::Mermaid).unwrap();
            let (back, _) = crate::diagram::parse(DiagramLang::Mermaid, &printed)
                .unwrap_or_else(|e| panic!("{e}\n{printed}"));
            let (Model::Graph(a), Model::Graph(b)) = (own, back) else {
                panic!("graph");
            };
            let labels = |g: &Graph| {
                let mut v: Vec<(String, String)> = g
                    .nodes
                    .iter()
                    .map(|n| (n.label.clone(), format!("{:?}", n.shape)))
                    .collect();
                v.sort();
                v
            };
            assert_eq!(labels(&b), labels(&a), "{printed}");
            assert_eq!(b.clusters.len(), a.clusters.len(), "{printed}");
            assert_eq!(b.edges.len(), a.edges.len(), "{printed}: {a:?}");
        }
    }

    #[test]
    fn converted_diagram_layout_and_ids_are_the_same_picture() {
        let text = "flowchart LR\n  title Sign-in flow\n  Auth[Sign in] --> API[API]\n  API --> DB[(Database)]\n  API --> Queue[Jobs]\n  Queue --> Worker[Worker]\n";
        let (model, _) = crate::diagram::parse(DiagramLang::Mermaid, text).unwrap();
        let d2 = print(&model, DiagramLang::D2).unwrap();
        let ctx = crate::source_element::Ctx::new(None, false);
        let original = block("d1", DiagramLang::Mermaid, text);
        let converted = block("d1", DiagramLang::D2, &d2);
        let a = crate::diagram::expand(&original, &ctx, None).unwrap();
        let b = crate::diagram::expand(&converted, &ctx, None).unwrap();
        let norm = |children: &[Element]| -> Vec<String> {
            let mut out: Vec<String> = children
                .iter()
                .map(|c| {
                    format!(
                        "{}|{}|{:.2},{:.2},{:.2},{:.2}|{}|{}|{}",
                        c.id,
                        c.kind,
                        c.x,
                        c.y,
                        c.w,
                        c.h,
                        c.label.clone().unwrap_or_default(),
                        c.style.stroke,
                        c.style.fill
                    )
                })
                .collect();
            out.sort();
            out
        };
        assert_eq!(norm(&a), norm(&b), "D2 source:\n{d2}");
        // Node ids (marks and placed keys) survive the conversion.
        assert!(a.iter().any(|c| c.id == "d1/n/Auth"));
        assert!(b.iter().any(|c| c.id == "d1/n/Auth"));
        let (_, warnings) = crate::diagram::parse(DiagramLang::D2, &d2).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn sequence_round_trip_keeps_groups_notes_activation_and_frames() {
        let source = "sequenceDiagram\n  title Login\n  box #f4f4ff Frontend\n  participant U as User\n  end\n  participant A as API\n  U->>+A: POST /login\n  Note over U,A: waiting\n  loop Retry\n    A-->>-U: 401\n  end\n  alt ok\n    A->>U: 200\n  else bad\n    A->>U: 500\n  end\n";
        let (own, _) = crate::diagram::parse(DiagramLang::Mermaid, source).unwrap();
        let printed = print(&own, DiagramLang::Mermaid).unwrap();
        let (back, _) = crate::diagram::parse(DiagramLang::Mermaid, &printed).unwrap();
        let (Model::Sequence(a), Model::Sequence(b)) = (own, back) else {
            panic!("sequence");
        };
        assert_eq!(b.people.len(), a.people.len(), "{printed}");
        assert_eq!(b.people[0].label, "User", "{printed}");
        assert_eq!(b.people[0].group, Some(0), "{printed}");
        assert_eq!(b.people[1].label, "API", "{printed}");
        assert_eq!(b.groups.len(), 1, "{printed}");
        let kinds = |s: &Sequence| -> Vec<String> {
            s.events
                .iter()
                .map(|e| match e {
                    Event::Message(m) => format!(
                        "msg:{}:{}:{}:{}:{}:{}",
                        m.from, m.to, m.text, m.dashed, m.activate, m.deactivate
                    ),
                    Event::Note {
                        first,
                        last,
                        side,
                        text,
                    } => {
                        format!("note:{first}:{last}:{side}:{text}")
                    }
                    Event::Activate(v) => format!("activate:{v}"),
                    Event::Deactivate(v) => format!("deactivate:{v}"),
                    Event::Open { kind, text, .. } => format!("open:{kind}:{text}"),
                    Event::Else(text) => format!("else:{text}"),
                    Event::End => "end".into(),
                    Event::Create(v) => format!("create:{v}"),
                    Event::Destroy(v) => format!("destroy:{v}"),
                })
                .collect()
        };
        assert_eq!(kinds(&b), kinds(&a), "{printed}");
    }

    #[test]
    fn d2_printing_covers_sequence_and_rejects_charts() {
        let (own, _) = crate::diagram::parse(
            DiagramLang::Mermaid,
            "sequenceDiagram\n  participant U as User\n  participant A as API\n  U->>A: GET\n  A-->>U: 200\n",
        )
        .unwrap();
        let printed = print(&own, DiagramLang::D2).unwrap();
        let (back, _) = crate::diagram::parse(DiagramLang::D2, &printed).unwrap();
        match back {
            Model::Sequence(seq) => {
                assert_eq!(seq.people.len(), 2);
                assert!(
                    seq.events
                        .iter()
                        .any(|e| matches!(e, Event::Message(m) if m.text == "GET"))
                );
            }
            other => panic!("not a sequence: {other:?}"),
        }
        let (chart, _) = crate::diagram::parse(
            DiagramLang::Mermaid,
            "pie title Pets\n \"Dogs\" : 3\n \"Cats\" : 2",
        )
        .unwrap();
        assert!(print(&chart, DiagramLang::D2).is_err());
    }

    #[test]
    fn make_block_from_selection_stores_text_and_placed_positions_in_one_undo_step() {
        use crate::app::tests::state;
        use crate::scene::{Arrowhead, Bindings, Style};
        let mut s = state();
        let mut a = Element::new("rect", 100.0, 100.0);
        a.id = "a".into();
        (a.x, a.y, a.w, a.h) = (100.0, 100.0, 120.0, 60.0);
        a.label = Some("Alpha".into());
        let mut b = Element::new("rect", 400.0, 300.0);
        b.id = "b".into();
        (b.x, b.y, b.w, b.h) = (400.0, 300.0, 140.0, 80.0);
        b.label = Some("Beta".into());
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "e1".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        arrow.style = Style {
            arrow_end: Some(Arrowhead::Arrow),
            ..Style::default()
        };
        s.store.document.elements.extend([a, b, arrow]);
        s.selected = vec!["a".into(), "b".into(), "e1".into()];
        let before = s.store.revision;
        assert!(make_block_from_selection(&mut s, DiagramLang::Mermaid));
        assert_eq!(s.store.document.elements.len(), 1);
        assert_eq!(s.store.revision, before + 1, "one undo step");
        let block = &s.store.document.elements[0];
        assert_eq!(block.kind, "diagram");
        let data = block.diagram.as_ref().unwrap();
        assert!(
            data.text.contains("Alpha") && data.text.contains("Beta"),
            "{}",
            data.text
        );
        assert_eq!(data.placed.len(), 2, "{:?}", data.placed);
        // The node centres keep their relative positions in the block box.
        let a_center = data.placed.get("n0").unwrap();
        let b_center = data.placed.get("n1").unwrap();
        assert!(a_center[0] < b_center[0] && a_center[1] < b_center[1]);
        assert!(s.store.undo());
        assert_eq!(s.store.document.elements.len(), 3);
        assert_eq!(s.store.document.elements[0].id, "a");
    }

    #[test]
    fn copy_as_checks_the_selection() {
        use crate::app::tests::state;
        let mut s = state();
        assert!(can_copy_as(&s).is_err());
        let mut a = Element::new("rect", 100.0, 100.0);
        a.id = "a".into();
        a.label = Some("Alpha".into());
        s.store.document.elements.push(a);
        s.selected = vec!["a".into()];
        assert!(can_copy_as(&s).is_ok());
        let mut block = block("d1", DiagramLang::Mermaid, "flowchart LR\n A --> B\n");
        block.id = "d1".into();
        s.store.document.elements.push(block);
        s.selected = vec!["a".into(), "d1".into()];
        assert!(can_copy_as(&s).is_err());
    }
}
