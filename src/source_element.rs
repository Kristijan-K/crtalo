//! Source elements: kinds whose saved data is source text (or structured data) and which expand
//! into ordinary elements when drawn, like `timeline` and `chart` do. One registry and one
//! dispatcher here keep every render, export, replay, inspect, query, search and editing path
//! from needing a new branch per kind.
use crate::geometry::Point;
use crate::scene::{Document, Element};

/// An element lookup by id, for passes that also see elements not yet in a document.
pub type Finder<'a> = &'a dyn Fn(&str) -> Option<&'a Element>;

/// Context some source kinds need while looking at a drawing.
pub struct Ctx<'a> {
    /// The drawing, for kinds that read another element (a chart linked to a table).
    pub document: Option<&'a Document>,
    /// Whether the drawing is drawn on dark paper (read by colour-adapting source kinds).
    #[allow(dead_code)]
    pub dark: bool,
    /// A caller-supplied lookup, for passes that also see elements not yet in a document
    /// (a staged shape or a `Draft`).
    pub find: Option<Finder<'a>>,
    /// The active theme, when the caller has one (preserves custom Omarchy palettes and `meta.paper`).
    pub theme: Option<&'a crate::render::Theme>,
}

impl<'a> Ctx<'a> {
    pub fn new(document: Option<&'a Document>, dark: bool) -> Self {
        Self {
            document,
            dark,
            find: None,
            theme: None,
        }
    }

    pub fn with_find(find: Finder<'a>) -> Self {
        Self {
            document: None,
            dark: false,
            find: Some(find),
            theme: None,
        }
    }

    /// Attaches the caller's active theme so source kinds use its exact paper, ink and chrome colours.
    pub fn with_theme(mut self, theme: &'a crate::render::Theme) -> Self {
        self.dark = theme.dark;
        self.theme = Some(theme);
        self
    }

    /// The active theme, falling back to the default paper theme matching `dark`.
    pub fn resolved_theme(&self) -> crate::render::Theme {
        self.theme
            .copied()
            .unwrap_or_else(|| crate::render::Theme::on_paper(None, self.dark))
    }

    /// Whether a lookup is available (a document or an explicit finder).
    pub fn has_lookup(&self) -> bool {
        self.find.is_some() || self.document.is_some()
    }

    /// Looks an element up by id through the finder, or the document's elements.
    pub fn lookup(&self, id: &str) -> Option<&'a Element> {
        match self.find {
            Some(find) => find(id),
            None => self
                .document
                .and_then(|doc| doc.elements.iter().find(|e| e.id == id)),
        }
    }
}

/// Why a source element could not be read, with the 1-based line when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceError {
    pub line: Option<u32>,
    pub message: String,
}

impl SourceError {
    /// Builds an error from a parser's message. A leading `line N: ` is kept as `line` and removed
    /// from `message`; [`SourceError::full`] puts it back for the error card and the editor.
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        if let Some(rest) = message.strip_prefix("line ")
            && let Some((number, rest)) = rest.split_once(": ")
            && let Ok(line) = number.parse::<u32>()
        {
            return Self {
                line: Some(line),
                message: rest.to_owned(),
            };
        }
        Self {
            line: None,
            message,
        }
    }

    /// The message as parsers write it, with its line prefix when there is one.
    pub fn full(&self) -> String {
        match self.line {
            Some(line) => format!("line {line}: {}", self.message),
            None => self.message.clone(),
        }
    }
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.full())
    }
}

impl std::error::Error for SourceError {}

/// One mark a source kind exposes to arrows, callouts and pins.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: String,
    pub point: Point,
    pub shown: bool,
}

/// A kind of source element: its payload field, parser, expansion and marks.
pub trait SourceKind: Sync {
    fn kind(&self) -> &'static str;
    /// The human name shown in lists and menus.
    fn title(&self) -> &'static str;
    fn source<'e>(&self, e: &'e Element) -> Option<&'e str>;
    fn source_mut<'e>(&self, e: &'e mut Element) -> Option<&'e mut String>;
    /// Replaces the source when it parses; a bad edit is refused and leaves the element as it was.
    fn set_source(&self, e: &mut Element, text: String) -> Result<Vec<String>, SourceError>;
    /// Clears this kind's payload, for copies and new elements of another kind.
    fn clear(&self, e: &mut Element);
    /// The replay progress stored on the element (`timeline.until`, `chart.reveal`).
    fn reveal(&self, _e: &Element) -> Option<f32> {
        None
    }
    /// The element at a replay position: a timeline cut time or a chart's reveal share.
    fn with_progress(&self, e: &Element, _progress: f32) -> Element {
        e.clone()
    }
    /// Whether the element's own style paints a fill (charts draw only their children's fills).
    fn uses_own_fill(&self) -> bool {
        true
    }
    /// The children to draw at `reveal` (None = finished), in world coordinates.
    fn expand(
        &self,
        e: &Element,
        ctx: &Ctx,
        reveal: Option<f32>,
    ) -> Result<Vec<Element>, SourceError>;
    /// The error card shown when the source does not parse (or a link does not resolve).
    fn error_parts(&self, e: &Element, err: &SourceError) -> Vec<Element>;
    /// The element with any reference to other elements resolved (a chart's linked table).
    fn resolved(&self, _e: &Element, _ctx: &Ctx) -> Result<Option<Element>, SourceError> {
        Ok(None)
    }
    /// Whether resolving this element needs the drawing's element index.
    fn needs_index(&self) -> bool {
        false
    }
    /// Marks a source can bind to.
    fn mark_ids(&self, _e: &Element, _ctx: &Ctx) -> Vec<String> {
        vec![]
    }
    /// Where a mark is, when it is shown.
    fn mark_point(&self, _e: &Element, _ctx: &Ctx, _id: &str) -> Option<Point> {
        None
    }
    /// Where a mark meets a connector coming from `towards`, in world coordinates. Kinds with a
    /// visible node shape override this to meet the node's boundary instead of its centre.
    fn mark_toward(&self, e: &Element, ctx: &Ctx, id: &str, _towards: Point) -> Option<Point> {
        self.mark_point(e, ctx, id)
    }
    /// Where a mark sits in the finished picture (for callouts and pins).
    fn final_mark_point(&self, e: &Element, ctx: &Ctx, id: &str) -> Option<Point> {
        self.mark_point(e, ctx, id)
    }
    /// Every mark with whether it is shown, or why the host's link cannot be read.
    fn marks(&self, e: &Element, ctx: &Ctx) -> Result<Vec<Mark>, SourceError> {
        Ok(self
            .mark_ids(e, ctx)
            .into_iter()
            .map(|id| match self.mark_point(e, ctx, &id) {
                Some(point) => Mark {
                    id,
                    point,
                    shown: true,
                },
                None => Mark {
                    id,
                    point: [0.0, 0.0],
                    shown: false,
                },
            })
            .collect())
    }
    fn nearest_mark(&self, _e: &Element, _ctx: &Ctx, _at: Point, _within: f32) -> Option<String> {
        None
    }
    /// The noun marks of this kind go by in messages.
    fn mark_noun(&self) -> &'static str {
        "mark"
    }
    /// Text the source contributes to search, get_state and inspect.
    fn searchable(&self, e: &Element) -> Vec<String> {
        self.source(e)
            .map(|s| vec![s.to_owned()])
            .unwrap_or_default()
    }
    /// Children in pen order plus each child's share of the element's draw time.
    fn replay_parts(&self, e: &Element, ctx: &Ctx) -> Vec<(Element, f32)> {
        let children = self.expand(e, ctx, None).unwrap_or_default();
        let n = children.len().max(1) as f32;
        children.into_iter().map(|c| (c, 1.0 / n)).collect()
    }
    /// Extra reach beyond the box (linked-table error text, chart labels), for culling and export.
    fn reach(&self, e: &Element) -> [f32; 4] {
        crate::geometry::painted_bounds(e, &[])
    }
    #[allow(dead_code)]
    fn max_chars(&self) -> usize;
}

/// Every registered source kind.
pub const KINDS: &[&dyn SourceKind] = &[
    &crate::timeline::KIND,
    &crate::chart::KIND,
    &crate::diagram::KIND,
    &crate::shape::KIND,
    &crate::uml::class::KIND,
    &crate::uml::sequence::KIND,
];

/// The source kind of an element, by its `kind`.
pub fn of(e: &Element) -> Option<&'static dyn SourceKind> {
    named(&e.kind)
}

/// The source kind registered under a kind name.
pub fn named(kind: &str) -> Option<&'static dyn SourceKind> {
    KINDS.iter().copied().find(|k| k.kind() == kind)
}

/// Whether a kind name is a source kind.
pub fn is_source(kind: &str) -> bool {
    named(kind).is_some()
}

/// Clears every registered source kind's payload on `e`.
pub fn clear(e: &mut Element) {
    for kind in KINDS {
        kind.clear(e);
    }
}

/// Every searchable string a source element carries (its label is handled by callers).
pub fn searchable(e: &Element) -> Vec<String> {
    of(e).map(|kind| kind.searchable(e)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::drawing_search::{TextField, fields_of};
    use crate::canvas_api::inspect::{InspectOptions, inspect_document, source_labels};
    use crate::export::{Options, svg};
    use crate::render::Theme;
    use crate::scene::{Document, Element, Viewport};

    fn probe_document(kind: &str) -> Document {
        let mut e = Element::new(kind, 40.0, 50.0);
        e.id = format!("probe-{kind}");
        if kind == "shape" {
            e.label = Some("Shape probe".into());
            e.shape = Some(crate::scene::ShapeData {
                parts: crate::shape::rect_parts(),
                ..Default::default()
            });
        }
        let mut doc = Document::default();
        doc.elements.push(e);
        doc
    }

    #[test]
    fn source_error_keeps_the_line_number() {
        let err = SourceError::new("line 7: bad thing");
        assert_eq!(err.line, Some(7));
        assert_eq!(err.message, "bad thing");
        assert_eq!(err.full(), "line 7: bad thing");
        let plain = SourceError::new("linked table t is missing");
        assert_eq!(plain.line, None);
        assert_eq!(plain.full(), "linked table t is missing");
    }

    #[test]
    fn set_source_validates_and_clears_through_the_adapter() {
        for kind in KINDS {
            let name = kind.kind();
            let mut doc = probe_document(name);
            let e = &mut doc.elements[0];
            if kind.source(e).is_none() {
                assert!(kind.set_source(e, "x".into()).is_err());
                kind.clear(e);
                if name == "shape" {
                    assert!(e.shape.is_none(), "shape clears its payload");
                } else if name == "uml_class" {
                    assert!(e.uml_class.is_none(), "class clears its payload");
                }
                continue;
            }
            let original = kind.source(e).expect("source").to_owned();
            let bad = match name {
                "timeline" => "lane",
                "chart" => "chart nope",
                _ => "!",
            };
            assert!(kind.set_source(e, bad.into()).is_err(), "{name} refuses");
            assert_eq!(kind.source(e), Some(original.as_str()), "{name} keeps");

            let extra = match name {
                "timeline" => "2026 event ana Extra",
                "chart" => "chart bar\ndata\nQ,A\nq1,1\n",
                _ => original.as_str(),
            };
            if name == "timeline" {
                let next = format!("{original}{extra}\n");
                kind.set_source(e, next.clone()).expect("valid timeline");
                assert!(kind.source(e).unwrap().contains("Extra"));
            } else if name == "chart" {
                kind.set_source(e, extra.into()).expect("valid chart");
                assert!(kind.source(e).unwrap().contains("q1"));
            }
            kind.clear(e);
            assert_eq!(kind.source(e), None, "{name} clears its payload");
        }
    }

    #[test]
    fn every_source_kind_is_routed() {
        for kind in KINDS {
            let name = kind.kind();
            let doc = probe_document(name);
            let e = &doc.elements[0];
            assert_eq!(of(e).map(|k| k.kind()), Some(name), "{name} dispatches");
            assert!(is_source(name));
            assert_eq!(named(name).map(|k| k.kind()), Some(name));
            assert_eq!(
                kind.title().to_uppercase().replace(' ', "_"),
                name.to_uppercase()
            );

            if let Some(source) = kind.source(e) {
                assert!(!source.is_empty(), "{name} has source");
                let fields = fields_of(e);
                assert!(
                    fields
                        .iter()
                        .any(|(field, text)| *field == TextField::Source(name) && text == source),
                    "{name} is searchable source text"
                );
            }

            let ctx = Ctx::new(Some(&doc), false);
            let children = kind.expand(e, &ctx, None).expect("children");
            assert!(!children.is_empty(), "{name} expands to children");
            let label = children
                .iter()
                .find_map(|child| {
                    (child.kind == "text")
                        .then_some(child.label.as_deref())
                        .flatten()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                })
                .expect("a text child to see");
            let token = label.split_whitespace().next().expect("label word");

            let theme = Theme::on_paper(None, false);
            let rendered = crate::render::source_children_for_test(e, &theme, doc.version, None);
            assert!(
                rendered
                    .iter()
                    .any(|child| child.kind == "text" && child.label.as_deref() == Some(label)),
                "{name} render expands its children"
            );

            let viewport = Viewport::default();
            let options = Options {
                viewport: &viewport,
                size: [900.0, 700.0],
                dark: false,
                paper: None,
                only: None,
                assets: &[],
                mine: None,
            };
            let svg = svg(&doc, &options);
            assert!(
                svg.contains(token),
                "{name} export draws its text {token:?}"
            );

            assert!(
                !kind.replay_parts(e, &ctx).is_empty(),
                "{name} replay parts"
            );
            let plan = crate::replay::ReplayPlan::new(&doc, Some(4.0), None);
            assert!(plan.ink_duration() > 0.0, "{name} replay has ink");

            let labels = source_labels(&doc, false, 0);
            assert!(
                labels.iter().any(|(text, _)| text == label),
                "{name} inspect sees its labels"
            );
            let report =
                inspect_document(&doc, [0.0, 0.0, 900.0, 700.0], &InspectOptions::default());
            assert!(!report.blank, "{name} inspect is not blank");

            let searchable = crate::canvas_api::query::searchable(e);
            if let Some(source) = kind.source(e) {
                assert!(searchable.contains(source), "{name} query sees its text");
            } else {
                assert!(searchable.contains(token), "{name} query sees its label");
            }
        }
    }
}
