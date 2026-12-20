//! Detects pasted content and turns it into editable scene elements without Rune types.
#![allow(dead_code)]

pub(crate) mod build;
pub(crate) mod chart;
mod code;
pub(crate) mod colour;
mod compose;
mod detect;
mod excalidraw;
pub(crate) mod graph;
mod language;
pub(crate) mod layout;
mod markdown;
pub(crate) mod mermaid;
mod openapi;
pub(crate) mod preflight;
pub(crate) mod route;
mod sql;
pub(crate) mod svg;
pub(crate) mod table;
pub(crate) mod text;
mod timeline;
pub(crate) mod to_d2;
pub(crate) mod to_mermaid;

use crate::scene::{Author, DiagramLang, Document, Element, Hand, SourceData};
use std::collections::HashMap;

#[cfg(test)]
mod corpus;
#[cfg(test)]
mod hardening;
#[cfg(test)]
mod held_out;
#[cfg(test)]
mod probe;
#[cfg(test)]
mod round5;
#[cfg(test)]
mod tests;

/// The interpretation selected for a paste.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// A diagram block: Mermaid or D2 source kept as one editable element.
    DiagramBlock(DiagramLang),
    /// Loose shapes read from a diagram's source, by language.
    DiagramShapes(DiagramLang),
    /// Native UML class elements read from a Mermaid class diagram.
    UmlClasses,
    /// One native UML sequence element from a Mermaid sequence diagram.
    UmlSequence,
    /// A Mermaid diagram drawn as a picture. Not a reading of text: only the paste chooser offers it.
    Picture,
    Crtalo,
    Excalidraw,
    Svg,
    Mermaid,
    Sql,
    Compose,
    OpenApi,
    Table,
    /// A timeline's source text, as one timeline element that stays editable.
    Timeline,
    /// Delimited rows as a chart element. None guesses the chart type from the rows.
    Chart(Option<crate::chart::Kind>),
    /// A Markdown note: one card that shows the text as formatted Markdown.
    Markdown,
    Code,
    Url,
    Prose,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub format: Format,
    pub detail: String,
    pub confidence: f32,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub at: [f32; 2],
    pub hand: Hand,
    pub dark: bool,
    pub theme: Option<crate::render::Theme>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            at: [0.0, 0.0],
            hand: Hand::Clean,
            dark: false,
            theme: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Imported {
    pub elements: Vec<Element>,
    pub warnings: Vec<String>,
}

const MAX_SOURCE: usize = 500_000;

/// The chart type a table's rows suggest, as a chart opened from a table guesses it.
pub fn chart_guess(rows: &[Vec<String>]) -> crate::chart::Kind {
    chart::guess(rows)
}

/// Whether a paste offers chart readings: delimited rows with a numeric column.
pub fn chart_offered(text: &str) -> bool {
    chart::offered(text)
}

pub use detect::is_json_object_array_table;
pub use svg::{decode_data_image_uri, extract_svg};

/// Detect likely paste formats, most likely first.
pub fn detect(text: &str, html: Option<&str>) -> Vec<Candidate> {
    detect::detect(text, html)
}

/// The Mermaid kind a text is, when it reads as Mermaid at all, whether or not it can be drawn.
pub fn mermaid_kind(text: &str) -> Option<&'static str> {
    mermaid::looks_like(text).map(|kind| kind.name())
}

/// Whether a text reads as Markdown first: several Markdown signals, and not a Mermaid diagram, a
/// single fenced block or a Markdown table alone.
pub fn markdown_first(text: &str) -> bool {
    detect::markdown_first(text)
}

/// Whether the paste chooser offers Markdown for a text: any text that reads as Markdown, or a
/// Markdown table.
pub fn markdown_offered(text: &str) -> bool {
    detect::markdown_offered(text)
}

/// The size a new Markdown note of `text` starts at (see `markdown::note_size`).
pub fn markdown_note_size(text: &str, plain: bool) -> [f32; 2] {
    markdown::note_size(text, plain)
}

/// A Markdown note from a file or a paste. A plain note shows its text exactly as written.
pub fn markdown_note(text: &str, options: &Options, plain: bool) -> Result<Imported, String> {
    if text.len() > MAX_SOURCE {
        return Err("Source exceeds the 500 KB import limit".into());
    }
    if text.trim().is_empty() {
        return Err("Nothing to import".into());
    }
    let mut canvas = markdown::canvas(text, options.hand, plain);
    finish(&mut canvas, Format::Markdown, text, options)
}

pub fn guess_language(text: &str) -> Option<&'static str> {
    language::guess(text)
}

/// A bounded prefix ending on a character boundary.
fn sample(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Import untrusted content, creating fresh IDs and placing it around the requested point.
pub fn import(format: Format, text: &str, options: &Options) -> Result<Imported, String> {
    let max_bytes = match format {
        Format::Svg => crate::assets::MAX_SVG_BYTES,
        Format::Excalidraw | Format::Crtalo => 8 * 1024 * 1024,
        _ => MAX_SOURCE,
    };
    if text.len() > max_bytes {
        return Err(match format {
            Format::Svg => "Source exceeds the 4 MB import limit".into(),
            Format::Excalidraw | Format::Crtalo => "Source exceeds the 8 MB import limit".into(),
            _ => "Source exceeds the 500 KB import limit".into(),
        });
    }
    if text.trim().is_empty() {
        return Err("Nothing to import".into());
    }
    if options
        .at
        .iter()
        .any(|v| !v.is_finite() || v.abs() > 900_000.0)
    {
        return Err("Invalid import position".into());
    }
    let source = unfence(text).1;
    let mut canvas = match format {
        Format::Picture => return Err("A picture is not read from text".into()),
        Format::DiagramBlock(lang) => return diagram_block(lang, source, options),
        Format::UmlClasses => uml_classes(source, options.hand)?,
        Format::UmlSequence => uml_sequence(source, options.hand)?,
        Format::DiagramShapes(lang) => match lang {
            DiagramLang::Mermaid => match chart::from_mermaid(source, options.hand) {
                Some(canvas) => canvas?,
                None => mermaid::import(source, options.hand)?,
            },
            DiagramLang::D2 => d2_shapes(source, options.hand)?,
        },
        // A Mermaid pie or xychart is a native chart; other Mermaid diagrams are shapes.
        Format::Mermaid => match chart::from_mermaid(source, options.hand) {
            Some(canvas) => canvas?,
            None => mermaid::import(source, options.hand)?,
        },
        Format::Chart(kind) => chart::import(source, kind, options.hand)?,
        Format::Sql => sql::import(source, options.hand)?,
        Format::Table => table::import(source, options.hand)?,
        Format::Timeline => timeline::import(source, options.hand)?,
        // Markdown keeps its text whole: a fence around all of it is part of the document.
        Format::Markdown => markdown::canvas(text, options.hand, false),
        Format::Code => code::import(text, options.hand, options.dark),
        Format::Compose => compose::import(source, options.hand)?,
        Format::Excalidraw => excalidraw::import(source, options.hand)?,
        Format::Svg => svg::import(source, options.hand)?,
        Format::OpenApi => openapi::import(source, options.hand)?,
        Format::Crtalo => crtalo(source, options.hand)?,
        Format::Text | Format::Prose | Format::Url => {
            let mut canvas = build::Canvas::new(options.hand);
            let clipped = text::clip(text, 8_000);
            if clipped.len() < text.len() {
                canvas.warnings.push("Text was truncated".into());
            }
            let width = text::comfortable(&clipped, 16.0).clamp(160.0, 500.0);
            let [_, h] = text::block(&clipped, 16.0, width);
            canvas.text_in([0.0, 0.0, width, h + 8.0], &clipped, 16.0, "auto");
            canvas
        }
    };
    finish(&mut canvas, format, text, options)
}

/// A pasted Mermaid or D2 source as one diagram block element, centred on the paste point.
/// Keeps the block's own natural aspect: its width starts at the kind's default and the height
/// follows the parsed diagram.
fn diagram_block(lang: DiagramLang, source: &str, options: &Options) -> Result<Imported, String> {
    let mut e = Element::new("diagram", options.at[0], options.at[1]);
    if let Some(data) = e.diagram.as_mut() {
        data.lang = lang;
        data.text = source.to_owned();
    }
    e.author = Some(Author::Import);
    e.hand = Some(options.hand);
    let kind = crate::source_element::of(&e)
        .ok_or_else(|| "The diagram kind is not registered".to_owned())?;
    let warnings = kind
        .set_source(&mut e, source.to_owned())
        .map_err(|err| err.full())?;
    let doc = Document {
        elements: vec![e.clone()],
        ..Document::default()
    };
    doc.validate()
        .map_err(|err| format!("Imported content is invalid: {err}"))?;
    Ok(Imported {
        elements: vec![e],
        warnings,
    })
}

/// Native UML class elements from a Mermaid class diagram.
fn uml_classes(source: &str, hand: Hand) -> Result<build::Canvas, String> {
    let source = mermaid::open(source).ok_or("This is not a Mermaid class diagram")?;
    if source.kind != mermaid::Kind::Class {
        return Err("This is not a Mermaid class diagram".into());
    }
    let graph = mermaid::class::parse(&source);
    if graph.nodes.is_empty() {
        return Err("This Mermaid class diagram has nothing to draw".into());
    }
    preflight::graph(graph.nodes.len(), graph.edges.len())?;
    Ok(build::build(&graph, hand))
}

/// One native UML sequence element from Mermaid `sequenceDiagram` source.
fn uml_sequence(source: &str, hand: Hand) -> Result<build::Canvas, String> {
    let text = source.trim().to_owned();
    let (_, warnings) = crate::uml::sequence::parse_text(&text).map_err(|err| err.full())?;
    let mut e = Element::new("uml_sequence", 0.0, 0.0);
    if let Some(data) = e.uml_sequence.as_mut() {
        data.text = text;
    }
    crate::uml::sequence::sync_size(&mut e);
    e.hand = Some(hand);
    let mut canvas = build::Canvas::new(hand);
    canvas.elements.push(e);
    canvas.warnings.extend(warnings);
    Ok(canvas)
}

/// Loose shapes from a D2 source, using the same parser and graph builder as a D2 block.
fn d2_shapes(source: &str, hand: Hand) -> Result<build::Canvas, String> {
    let (model, warnings) =
        crate::diagram::parse(DiagramLang::D2, source).map_err(|err| err.full())?;
    let mut canvas = match model {
        crate::diagram::Model::Graph(graph) => build::build(&graph, hand),
        crate::diagram::Model::Sequence(sequence) => mermaid::sequence::draw(&sequence, hand),
        crate::diagram::Model::Chart(dsl) => chart::import(&dsl, None, hand)?,
    };
    canvas.warnings.extend(warnings);
    Ok(canvas)
}

fn crtalo(text: &str, hand: Hand) -> Result<build::Canvas, String> {
    preflight::json(text)?;
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid Crtalo JSON: {e}"))?;
    let elements: Vec<Element> = if value.is_array() {
        serde_json::from_value(value).map_err(|e| format!("Invalid Crtalo elements: {e}"))?
    } else {
        let doc: Document =
            serde_json::from_value(value).map_err(|e| format!("Invalid Crtalo document: {e}"))?;
        doc.validate()?;
        doc.elements
    };
    let doc = Document {
        elements: elements.clone(),
        ..Document::default()
    };
    doc.validate()?;
    Ok(build::Canvas {
        elements,
        hand,
        warnings: vec![],
    })
}

fn finish(
    canvas: &mut build::Canvas,
    format: Format,
    source: &str,
    options: &Options,
) -> Result<Imported, String> {
    if canvas.elements.is_empty() {
        return Err("Nothing to draw".into());
    }
    // Never trust imported IDs or references; preserve internal binding and parent relationships.
    let mut ids = HashMap::new();
    for e in &canvas.elements {
        if e.id.is_empty() || ids.insert(e.id.clone(), build::fresh()).is_some() {
            return Err("Missing or duplicate element ID".into());
        }
    }
    let group = format!("group_{}", uuid::Uuid::new_v4().simple());
    let b = build::extent(&canvas.elements);
    let dx = options.at[0] - (b[0] + b[2] / 2.0);
    let dy = options.at[1] - (b[1] + b[3] / 2.0);
    for e in &mut canvas.elements {
        e.id = ids[&e.id].clone();
        e.x += dx;
        e.y += dy;
        e.group = Some(group.clone());
        e.parent = e.parent.as_ref().and_then(|id| ids.get(id).cloned());
        if let Some(b) = &mut e.bindings {
            b.start_id = b.start_id.as_ref().and_then(|id| ids.get(id).cloned());
            b.end_id = b.end_id.as_ref().and_then(|id| ids.get(id).cloned());
        }
        e.author = Some(Author::Import);
        e.hand = Some(options.hand);
        e.source = None;
    }
    // A Markdown card already holds its source, so it does not keep a second copy.
    if format != Format::Markdown {
        canvas.elements[0].source = Some(SourceData {
            format: format_name(format).into(),
            text: source.into(),
        });
    }
    let theme = options
        .theme
        .unwrap_or_else(|| crate::render::Theme::on_paper(None, options.dark));
    crate::contrast::adapt_imported_elements(&mut canvas.elements, &theme);
    let doc = Document {
        elements: canvas.elements.clone(),
        ..Document::default()
    };
    doc.validate()
        .map_err(|e| format!("Imported content is invalid: {e}"))?;
    Ok(Imported {
        elements: std::mem::take(&mut canvas.elements),
        warnings: std::mem::take(&mut canvas.warnings),
    })
}

fn format_name(format: Format) -> &'static str {
    match format {
        Format::DiagramBlock(_) => "diagram",
        Format::DiagramShapes(lang) => lang.name(),
        Format::UmlClasses => "uml_classes",
        Format::UmlSequence => "uml_sequence",
        Format::Picture => "picture",
        Format::Crtalo => "crtalo",
        Format::Excalidraw => "excalidraw",
        Format::Svg => "svg",
        Format::Mermaid => "mermaid",
        Format::Sql => "sql",
        Format::Compose => "compose",
        Format::OpenApi => "openapi",
        Format::Table => "table",
        Format::Timeline => "timeline",
        Format::Chart(_) => "chart",
        Format::Markdown => "markdown",
        Format::Code => "code",
        Format::Url => "url",
        Format::Prose => "prose",
        Format::Text => "text",
    }
}

/// A fence label and body: the whole trimmed text when it is one fence, otherwise the first
/// fence found embedded in longer text (so a Mermaid block pasted with surrounding prose is
/// still found), otherwise the text unchanged.
fn unfence(text: &str) -> (Option<&str>, &str) {
    let t = text.trim();
    for marker in ["```", "~~~"] {
        if let Some(rest) = t.strip_prefix(marker)
            && let Some((header, body)) = rest.split_once('\n')
            && let Some(end) = body.rfind(marker)
            && body[end + marker.len()..].trim().is_empty()
        {
            return (Some(header.trim()).filter(|h| !h.is_empty()), &body[..end]);
        }
    }
    find_fence(sample(text, 128_000)).unwrap_or((None, text))
}

/// The first well-formed ```lang / ~~~lang fenced block found anywhere in bounded text.
/// Markdown and Mermaid both accept `~~~` as an alternative to backticks.
fn find_fence(text: &str) -> Option<(Option<&str>, &str)> {
    for marker in ["```", "~~~"] {
        let mut at = 0;
        for _ in 0..200 {
            let Some(found) = text[at..].find(marker) else {
                break;
            };
            let start = at + found;
            let after = &text[start + marker.len()..];
            if let Some(nl) = after.find('\n') {
                let header = after[..nl].trim();
                let body = &after[nl + 1..];
                if let Some(end) = body.find(marker) {
                    return Some((Some(header).filter(|h| !h.is_empty()), &body[..end]));
                }
            }
            at = start + marker.len();
        }
    }
    None
}

pub fn to_mermaid(elements: &[Element]) -> String {
    to_mermaid::convert(elements)
}

pub fn to_d2(elements: &[Element]) -> String {
    to_d2::convert(elements)
}

#[cfg(test)]
mod api_tests {
    use super::*;
    #[test]
    fn crtalo_roundtrip_remaps_bindings_and_other_formats_validate() {
        let options = Options::default();
        let initial = import(Format::Mermaid, "flowchart LR\nA-->B", &options).unwrap();
        let doc = Document {
            elements: initial.elements,
            ..Document::default()
        };
        let json = serde_json::to_string(&doc).unwrap();
        let copied = import(Format::Crtalo, &json, &options).unwrap();
        assert_ne!(doc.elements[0].id, copied.elements[0].id);
        let arrow = copied.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let b = arrow.bindings.as_ref().unwrap();
        assert!(
            copied
                .elements
                .iter()
                .any(|e| Some(&e.id) == b.start_id.as_ref())
        );
        assert!(
            copied
                .elements
                .iter()
                .any(|e| Some(&e.id) == b.end_id.as_ref())
        );
        for (f, input) in [
            (Format::Text, "hello"),
            (Format::Url, "https://example.com"),
            (Format::Prose, "A description of the system."),
            (Format::Code, "fn main() {}"),
        ] {
            let item = import(f, input, &options).unwrap();
            Document {
                elements: item.elements,
                ..Document::default()
            }
            .validate()
            .unwrap();
        }
    }

    #[test]
    fn native_uml_readings_and_loose_shapes_stay_distinct() {
        let class_source = "classDiagram\n  class Animal {\n    <<abstract>>\n    +String name\n    +speak()*\n  }\n  class Duck {\n    +quack()\n  }\n  Animal <|-- Duck\n  Car *-- Wheel\n  Pond o-- Duck\n  Customer \"1\" --> \"*\" Ticket\n";
        let native = import(Format::UmlClasses, class_source, &Options::default()).unwrap();
        let classes: Vec<_> = native
            .elements
            .iter()
            .filter(|e| e.kind == "uml_class")
            .collect();
        assert!(
            classes.iter().any(|e| {
                e.uml_class.as_ref().is_some_and(|d| {
                    d.name == "Animal" && d.kind == crate::scene::ClassKind::Abstract
                })
            }),
            "Animal is a native UML class"
        );
        let name_of = |id: &str| {
            native
                .elements
                .iter()
                .find(|e| e.id == id)
                .and_then(|e| e.uml_class.as_ref())
                .map(|d| d.name.as_str())
                .unwrap_or("")
        };
        let relation = |relation: crate::scene::Relation| {
            native
                .elements
                .iter()
                .find(|e| e.connector.as_ref().and_then(|c| c.relation) == Some(relation))
                .unwrap_or_else(|| panic!("missing {relation:?} connector"))
        };
        let generalization = relation(crate::scene::Relation::Generalization);
        assert_eq!(
            generalization.style.arrow_end,
            Some(crate::scene::Arrowhead::TriangleOpen)
        );
        let bindings = generalization.bindings.as_ref().unwrap();
        assert_eq!(name_of(bindings.start_id.as_deref().unwrap()), "Duck");
        assert_eq!(name_of(bindings.end_id.as_deref().unwrap()), "Animal");
        let comp = relation(crate::scene::Relation::Composition);
        assert_eq!(
            comp.style.arrow_start,
            Some(crate::scene::Arrowhead::Diamond)
        );
        let agg = relation(crate::scene::Relation::Aggregation);
        assert_eq!(
            agg.style.arrow_start,
            Some(crate::scene::Arrowhead::DiamondOpen)
        );
        let directed = relation(crate::scene::Relation::Directed);
        assert_eq!(
            directed.connector.as_ref().unwrap().start_label.as_deref(),
            Some("1")
        );
        assert_eq!(
            directed.connector.as_ref().unwrap().end_label.as_deref(),
            Some("*")
        );
        let loose = import(Format::Mermaid, class_source, &Options::default()).unwrap();
        assert!(
            loose.elements.iter().all(|e| e.kind != "uml_class"),
            "the loose reading keeps plain shapes"
        );
        assert!(loose.elements.iter().any(|e| e.kind == "table"));
        assert!(loose.elements.iter().all(|e| e.connector.is_none()));

        let sequence = "sequenceDiagram\n  participant U as User\n  participant A as API\n  activate A\n  U->>+A: GET /login\n  alt ok\n    A-->>-U: 200\n  end\n";
        let native = import(Format::UmlSequence, sequence, &Options::default()).unwrap();
        assert_eq!(native.elements.len(), 1);
        let e = &native.elements[0];
        assert_eq!(e.kind, "uml_sequence");
        assert_eq!(e.uml_sequence.as_ref().unwrap().text, sequence.trim());
        let ctx = crate::source_element::Ctx::new(None, false);
        let children = crate::source_element::of(e)
            .unwrap()
            .expand(e, &ctx, None)
            .unwrap();
        assert!(
            children
                .iter()
                .any(|c| c.id.starts_with(&format!("{}/f/", e.id)))
        );
        assert!(
            children
                .iter()
                .any(|c| c.id.starts_with(&format!("{}/a/", e.id)))
        );
        assert!(children.iter().filter(|c| c.kind == "arrow").count() >= 2);
        let loose = import(Format::Mermaid, sequence, &Options::default()).unwrap();
        assert!(loose.elements.iter().all(|e| e.kind != "uml_sequence"));
        assert!(loose.elements.iter().any(|e| e.kind == "arrow"));
    }

    #[test]
    fn mermaid_gets_fresh_group_and_valid_centered_elements() {
        let options = Options {
            at: [100.0, 200.0],
            hand: Hand::Sketch,
            dark: false,
            theme: None,
        };
        let source = "```mermaid\nflowchart LR\nA-->B\n```";
        let a = import(Format::Mermaid, source, &options).unwrap();
        let b = import(Format::Mermaid, source, &options).unwrap();
        assert_ne!(a.elements[0].id, b.elements[0].id);
        assert!(a.elements.iter().all(|e| e.group == a.elements[0].group
            && e.author == Some(Author::Import)
            && e.hand == Some(Hand::Sketch)));
        assert_eq!(a.elements[0].source.as_ref().unwrap().text, source);
        let bounds = build::extent(&a.elements);
        assert!((bounds[0] + bounds[2] / 2.0 - 100.0).abs() < 0.01);
        assert!((bounds[1] + bounds[3] / 2.0 - 200.0).abs() < 0.01);
        Document {
            elements: a.elements,
            ..Document::default()
        }
        .validate()
        .unwrap();
    }
}
