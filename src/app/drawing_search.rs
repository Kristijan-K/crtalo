//! Drawing-wide text search and replace: the pure core behind the command palette's
//! Find mode. It knows nothing about windows or keystrokes, so the palette, tests and any
//! later MCP tool all search exactly the same text the same way.
//!
//! Searchable surfaces, per element: its label, code-card text and title, table cells,
//! Markdown, timeline, chart and kept-source text, and a picture's alt text and kept source.
//! Locked elements are found but never changed; elements an AI claim owns are found, flagged
//! and skipped by replace. A replace builds one new document and the caller commits it once,
//! so the whole replace-all is a single undo step.
use crate::scene::{Document, Element};
use std::collections::HashSet;

/// Which elements a search looks through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchScope {
    /// Every element in the drawing.
    #[default]
    All,
    /// Only the current selection.
    Selection,
    /// Only elements that are not hidden.
    Visible,
    /// Only elements whose centre lies in the marked region.
    Region,
}

impl SearchScope {
    pub fn label(self) -> &'static str {
        match self {
            SearchScope::All => "All drawing",
            SearchScope::Selection => "Selection",
            SearchScope::Visible => "Visible",
            SearchScope::Region => "Region",
        }
    }

    /// The scopes in cycle order, for scope menus a later wave may add.
    #[allow(dead_code)]
    pub const ORDER: [SearchScope; 4] = [
        SearchScope::All,
        SearchScope::Selection,
        SearchScope::Visible,
        SearchScope::Region,
    ];

    pub fn next(self) -> SearchScope {
        match self {
            SearchScope::All => SearchScope::Selection,
            SearchScope::Selection => SearchScope::Visible,
            SearchScope::Visible => SearchScope::Region,
            SearchScope::Region => SearchScope::All,
        }
    }
}

/// One searchable text surface of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextField {
    Label,
    CodeText,
    CodeTitle,
    TableCell { row: usize, col: usize },
    Markdown,
    /// Source text of a source element, by its kind (`timeline`, `chart`, ...). The empty kind
    /// is the kept original source of a pasted element (`e.source`).
    Source(&'static str),
    ImageAlt,
    ImageSource,
}

impl TextField {
    /// The short name shown beside a hit, so the person knows where the text lives.
    pub fn label(self) -> String {
        match self {
            TextField::Label => "label".to_owned(),
            TextField::CodeText => "code".to_owned(),
            TextField::CodeTitle => "code title".to_owned(),
            TextField::TableCell { row, col } => format!("table R{}C{}", row + 1, col + 1),
            TextField::Markdown => "note".to_owned(),
            TextField::Source("") => "source".to_owned(),
            TextField::Source(kind) => kind.to_owned(),
            TextField::ImageAlt => "picture text".to_owned(),
            TextField::ImageSource => "picture source".to_owned(),
        }
    }
}

/// One match: where it is, what it matched, and whether replace may touch it.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub element_id: String,
    pub field: TextField,
    /// Byte range of the match inside that field's text.
    pub start: usize,
    pub end: usize,
    /// The exact text matched, kept so a stale hit can be recognised before replacing.
    pub matched: String,
    /// One line of context around the match, ellipsised, for the results list.
    pub snippet: String,
    /// Locked elements are listed but never replaced.
    pub locked: bool,
    /// Elements an AI job currently owns are listed but skipped by replace.
    pub claimed: bool,
}

impl SearchHit {
    /// Whether replace is allowed to change this hit.
    pub fn editable(&self) -> bool {
        !self.locked && !self.claimed
    }

    /// Why replace would skip this hit, for the status line.
    pub fn skip_reason(&self) -> Option<&'static str> {
        if self.locked {
            Some("locked")
        } else if self.claimed {
            Some("in use by AI")
        } else {
            None
        }
    }
}

/// What to look for, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub scope: SearchScope,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            case_sensitive: false,
            whole_word: false,
            scope: SearchScope::All,
        }
    }
}

/// Every match of the query in the document, in drawing order. The selection and region
/// arguments only matter for their scopes; the claimed ids flag hits replace must skip. An
/// empty query finds nothing.
pub fn find_hits(
    doc: &Document,
    options: &SearchOptions,
    selected: &[String],
    region: Option<[f32; 4]>,
    claimed_ids: &HashSet<String>,
) -> Vec<SearchHit> {
    if options.query.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for e in &doc.elements {
        if !in_scope(e, options.scope, selected, region) {
            continue;
        }
        for (field, text) in fields_of(e) {
            for (start, end) in find_matches(
                &text,
                &options.query,
                options.case_sensitive,
                options.whole_word,
            ) {
                hits.push(SearchHit {
                    element_id: e.id.clone(),
                    field,
                    start,
                    end,
                    matched: text[start..end].to_owned(),
                    snippet: snippet_of(&text, start, end),
                    locked: e.locked,
                    claimed: claimed_ids.contains(&e.id),
                });
            }
        }
    }
    hits
}

fn in_scope(
    e: &Element,
    scope: SearchScope,
    selected: &[String],
    region: Option<[f32; 4]>,
) -> bool {
    match scope {
        SearchScope::All => true,
        SearchScope::Selection => selected.iter().any(|id| id == &e.id),
        SearchScope::Visible => !e.hidden,
        SearchScope::Region => region.is_some_and(|[l, t, r, b]| {
            let cx = e.x + e.w / 2.0;
            let cy = e.y + e.h / 2.0;
            (l..=r).contains(&cx) && (t..=b).contains(&cy)
        }),
    }
}

/// The searchable surfaces of one element, in the order they are searched.
pub fn fields_of(e: &Element) -> Vec<(TextField, String)> {
    let mut out: Vec<(TextField, String)> = Vec::new();
    if let Some(label) = &e.label {
        out.push((TextField::Label, label.clone()));
    }
    if let Some(code) = &e.code {
        out.push((TextField::CodeText, code.text.clone()));
        if let Some(title) = &code.title {
            out.push((TextField::CodeTitle, title.clone()));
        }
    }
    if let Some(table) = &e.table {
        for (row, cells) in table.rows.iter().enumerate() {
            for (col, cell) in cells.iter().enumerate() {
                out.push((TextField::TableCell { row, col }, cell.clone()));
            }
        }
    }
    if let Some(markdown) = &e.markdown {
        out.push((TextField::Markdown, markdown.text.clone()));
    }
    if let Some(kind) = crate::source_element::of(e)
        && let Some(text) = kind.source(e)
    {
        out.push((TextField::Source(kind.kind()), text.to_owned()));
    }
    if let Some(source) = &e.source {
        out.push((TextField::Source(""), source.text.clone()));
    }
    if let Some(image) = &e.image {
        if let Some(alt) = &image.alt {
            out.push((TextField::ImageAlt, alt.clone()));
        }
        if let Some(source) = &image.source {
            out.push((TextField::ImageSource, source.text.clone()));
        }
    }
    out
}

/// Mutable access to one surface, for replace. None when the element no longer has it.
fn field_mut(e: &mut Element, field: TextField) -> Option<&mut String> {
    match field {
        TextField::Label => e.label.as_mut(),
        TextField::CodeText => e.code.as_mut().map(|c| &mut c.text),
        TextField::CodeTitle => e.code.as_mut().and_then(|c| c.title.as_mut()),
        TextField::TableCell { row, col } => e
            .table
            .as_mut()
            .and_then(|t| t.rows.get_mut(row))
            .and_then(|r| r.get_mut(col)),
        TextField::Markdown => e.markdown.as_mut().map(|m| &mut m.text),
        TextField::Source(kind) => {
            if kind.is_empty() {
                e.source.as_mut().map(|s| &mut s.text)
            } else {
                crate::source_element::of(e)
                    .filter(|k| k.kind() == kind)
                    .and_then(|k| k.source_mut(e))
            }
        }
        TextField::ImageAlt => e.image.as_mut().and_then(|i| i.alt.as_mut()),
        TextField::ImageSource => e
            .image
            .as_mut()
            .and_then(|i| i.source.as_mut())
            .map(|s| &mut s.text),
    }
}

/// Non-overlapping byte ranges where the query matches the text, left to right. Matching is
/// per character, so case folding never shifts a byte range.
pub fn find_matches(
    text: &str,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let needle: Vec<char> = query.chars().collect();
    if needle.is_empty() || needle.len() > chars.len() {
        return Vec::new();
    }
    let eq = |a: char, b: char| {
        if case_sensitive {
            a == b
        } else {
            a.to_lowercase().eq(b.to_lowercase())
        }
    };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= chars.len() {
        let hit = needle
            .iter()
            .enumerate()
            .all(|(k, n)| eq(chars[i + k].1, *n));
        if hit {
            let start = chars[i].0;
            let end = chars
                .get(i + needle.len())
                .map_or(text.len(), |(byte, _)| *byte);
            let before_ok = i == 0 || !whole_word || !word(chars[i - 1].1);
            let after_ok =
                i + needle.len() >= chars.len() || !whole_word || !word(chars[i + needle.len()].1);
            if before_ok && after_ok {
                out.push((start, end));
                i += needle.len();
                continue;
            }
        }
        i += 1;
    }
    out
}

/// One line of context around a match: up to 40 characters each side, whitespace flattened.
fn snippet_of(text: &str, start: usize, end: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let char_start = text[..start].chars().count();
    let char_end = char_start + text[start..end].chars().count();
    let from = char_start.saturating_sub(40);
    let to = (char_end + 40).min(chars.len());
    let flat: String = chars[from..to]
        .iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut snippet = flat;
    if from > 0 {
        snippet = format!("…{}", snippet);
    }
    if to < chars.len() {
        snippet = format!("{}…", snippet);
    }
    snippet.chars().take(120).collect()
}

/// What a replace did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplaceOutcome {
    /// Occurrences changed.
    pub replaced: usize,
    /// Occurrences left alone because their element is locked.
    pub skipped_locked: usize,
    /// Occurrences left alone because an AI job owns their element.
    pub skipped_claimed: usize,
}

/// Applies the replacement to every editable hit, returning the new document and the counts.
/// The caller commits the document once, so replace-all undoes in one step. Hits are grouped
/// by surface and applied back to front, so earlier byte ranges stay valid.
pub fn replace_hits(
    doc: &Document,
    hits: &[SearchHit],
    replacement: &str,
) -> (Document, ReplaceOutcome) {
    let mut next = doc.clone();
    let mut outcome = ReplaceOutcome::default();
    let mut editable: Vec<&SearchHit> = Vec::new();
    for hit in hits {
        if hit.locked {
            outcome.skipped_locked += 1;
        } else if hit.claimed {
            outcome.skipped_claimed += 1;
        } else {
            editable.push(hit);
        }
    }
    let mut surfaces: Vec<(String, TextField)> = Vec::new();
    for hit in &editable {
        let key = (hit.element_id.clone(), hit.field);
        if !surfaces.contains(&key) {
            surfaces.push(key);
        }
    }
    for (element_id, field) in surfaces {
        let Some(element) = next.elements.iter_mut().find(|e| e.id == element_id) else {
            continue;
        };
        let Some(text) = field_mut(element, field) else {
            continue;
        };
        let mut ranges: Vec<(usize, usize)> = editable
            .iter()
            .filter(|h| h.element_id == element_id && h.field == field)
            .map(|h| (h.start, h.end))
            .collect();
        ranges.sort_unstable_by_key(|r| std::cmp::Reverse(r.0));
        for (start, end) in ranges {
            if start <= end
                && end <= text.len()
                && text.is_char_boundary(start)
                && text.is_char_boundary(end)
            {
                text.replace_range(start..end, replacement);
                outcome.replaced += 1;
            }
        }
    }
    (next, outcome)
}

/// Replaces the single occurrence the hit names, when the text there is still what the hit
/// matched. Returns the new document, or None for a stale or protected hit.
pub fn replace_one(doc: &Document, hit: &SearchHit, replacement: &str) -> Option<Document> {
    if !hit.editable() {
        return None;
    }
    let mut next = doc.clone();
    let element = next.elements.iter_mut().find(|e| e.id == hit.element_id)?;
    let text = field_mut(element, hit.field)?;
    if text.get(hit.start..hit.end) != Some(hit.matched.as_str()) {
        return None;
    }
    text.replace_range(hit.start..hit.end, replacement);
    Some(next)
}

/// The world centre a hit should be jumped to: the painted bounds' centre. The palette's
/// Find jump now fits the whole bounds into the unobstructed rect instead; this stays for
/// callers that centre at the current zoom.
#[allow(dead_code)]
pub fn hit_centre(doc: &Document, hit: &SearchHit) -> Option<[f32; 2]> {
    let e = doc.elements.iter().find(|e| e.id == hit.element_id)?;
    let [x, y, w, h] = crate::canvas_api::geometry::element_bounds(doc, e);
    Some([x + w / 2.0, y + h / 2.0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{CodeData, Element, MarkdownData, TableData};

    fn boxed(id: &str, label: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 100.0;
        e.h = 60.0;
        e.label = Some(label.into());
        e
    }

    fn doc_with(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Default::default()
        }
    }

    fn hits_for(doc: &Document, query: &str) -> Vec<SearchHit> {
        find_hits(
            doc,
            &SearchOptions {
                query: query.into(),
                ..Default::default()
            },
            &[],
            None,
            &HashSet::new(),
        )
    }

    #[test]
    fn finds_labels_case_insensitively_by_default() {
        let doc = doc_with(vec![
            boxed("a", "Hello World", 0.0, 0.0),
            boxed("b", "other", 300.0, 0.0),
        ]);
        let hits = hits_for(&doc, "world");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].element_id, "a");
        assert_eq!(hits[0].matched, "World");
        assert!(hits[0].snippet.contains("Hello"));
    }

    #[test]
    fn case_sensitive_and_whole_word_narrow_the_matches() {
        let doc = doc_with(vec![boxed("a", "Cat catalog CAT", 0.0, 0.0)]);
        let sensitive = find_hits(
            &doc,
            &SearchOptions {
                query: "cat".into(),
                case_sensitive: true,
                whole_word: true,
                ..Default::default()
            },
            &[],
            None,
            &HashSet::new(),
        );
        assert!(
            sensitive.is_empty(),
            "lowercase whole-word cat is not there"
        );
        let whole = find_hits(
            &doc,
            &SearchOptions {
                query: "cat".into(),
                whole_word: true,
                ..Default::default()
            },
            &[],
            None,
            &HashSet::new(),
        );
        assert_eq!(
            whole.len(),
            2,
            "Cat and CAT, but not the cat inside catalog"
        );
        assert_eq!(
            find_matches("aaaa", "aa", true, false),
            vec![(0, 2), (2, 4)],
            "matches do not overlap"
        );
    }

    #[test]
    fn locked_and_claimed_hits_are_found_but_flagged() {
        let mut locked = boxed("l", "Fox", 0.0, 0.0);
        locked.locked = true;
        let doc = doc_with(vec![
            boxed("a", "Fox", 0.0, 0.0),
            locked,
            boxed("c", "Fox", 0.0, 0.0),
        ]);
        let claimed: HashSet<String> = ["c".to_owned()].into_iter().collect();
        let hits = find_hits(
            &doc,
            &SearchOptions {
                query: "fox".into(),
                ..Default::default()
            },
            &[],
            None,
            &claimed,
        );
        assert_eq!(hits.len(), 3);
        assert!(hits[0].editable());
        assert_eq!(hits[1].skip_reason(), Some("locked"));
        assert_eq!(hits[2].skip_reason(), Some("in use by AI"));
    }

    #[test]
    fn scopes_limit_where_search_looks() {
        let mut hidden = boxed("h", "Fox", 10.0, 10.0);
        hidden.hidden = true;
        let far = boxed("f", "Fox", 900.0, 900.0);
        let doc = doc_with(vec![boxed("a", "Fox", 10.0, 10.0), hidden, far]);
        let selected = vec!["f".to_owned()];
        let region = Some([0.0, 0.0, 200.0, 200.0]);
        let get = |scope| {
            find_hits(
                &doc,
                &SearchOptions {
                    query: "fox".into(),
                    scope,
                    ..Default::default()
                },
                &selected,
                region,
                &HashSet::new(),
            )
            .len()
        };
        assert_eq!(get(SearchScope::All), 3);
        assert_eq!(get(SearchScope::Selection), 1);
        assert_eq!(get(SearchScope::Visible), 2);
        assert_eq!(
            get(SearchScope::Region),
            2,
            "both near boxes are centred in the region"
        );
    }

    #[test]
    fn replace_all_changes_editable_text_in_every_surface_once() {
        let mut code = Element::new("code", 0.0, 0.0);
        code.id = "code".into();
        code.code = Some(CodeData {
            text: "let fox = foxes();".into(),
            ..Default::default()
        });
        let mut table = Element::new("table", 0.0, 0.0);
        table.id = "t".into();
        table.table = Some(TableData {
            rows: vec![vec!["Name".into(), "Fox".into()]],
            header: true,
            row_ids: Vec::new(),
        });
        let mut note = Element::new("markdown", 0.0, 0.0);
        note.id = "n".into();
        note.markdown = Some(MarkdownData {
            text: "A fox story".into(),
            plain: false,
        });
        let mut locked = boxed("l", "fox", 0.0, 0.0);
        locked.locked = true;
        let doc = doc_with(vec![
            boxed("a", "Fox run", 0.0, 0.0),
            code,
            table,
            note,
            locked,
        ]);
        let hits = hits_for(&doc, "fox");
        let (next, outcome) = replace_hits(&doc, &hits, "owl");
        assert_eq!(outcome.replaced, 5, "label, both code hits, cell, and note");
        assert_eq!(outcome.skipped_locked, 1);
        assert_eq!(outcome.skipped_claimed, 0);
        let by_id = |id: &str| next.elements.iter().find(|e| e.id == id).unwrap();
        assert_eq!(by_id("a").label.as_deref(), Some("owl run"));
        assert_eq!(
            by_id("code").code.as_ref().unwrap().text,
            "let owl = owles();"
        );
        assert_eq!(by_id("t").table.as_ref().unwrap().rows[0][1], "owl");
        assert_eq!(by_id("n").markdown.as_ref().unwrap().text, "A owl story");
        assert_eq!(
            by_id("l").label.as_deref(),
            Some("fox"),
            "locked text is untouched"
        );
        assert_eq!(
            doc.elements[0].label.as_deref(),
            Some("Fox run"),
            "the original is not mutated"
        );
    }

    #[test]
    fn replace_one_refuses_a_stale_hit() {
        let doc = doc_with(vec![boxed("a", "Fox", 0.0, 0.0)]);
        let mut hit = hits_for(&doc, "fox")[0].clone();
        let replaced = replace_one(&doc, &hit, "owl").expect("fresh hit replaces");
        assert_eq!(replaced.elements[0].label.as_deref(), Some("owl"));
        hit.matched = "different".into();
        assert!(
            replace_one(&doc, &hit, "owl").is_none(),
            "stale hits change nothing"
        );
    }

    #[test]
    fn an_empty_query_finds_nothing() {
        let doc = doc_with(vec![boxed("a", "Fox", 0.0, 0.0)]);
        assert!(hits_for(&doc, "").is_empty());
    }
}
