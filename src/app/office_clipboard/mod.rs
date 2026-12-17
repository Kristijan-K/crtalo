//! Office selections on the clipboard. Office writes a structured HTML fragment beside plain text,
//! and the platform names it under different clipboard formats. This module knows those names and
//! validates the one structured payload the drawing reads: a single bounded HTML table. Nothing
//! here guesses. A representation is used only when it is present and passes validation; the
//! caller falls back to the HTML, TSV, picture or text route otherwise, and never infers a whole
//! deck or workbook from one preview.
/// Most cells a copied Office table may have. Larger selections need a smaller range, because a
/// partial table would be silently wrong.
pub const MAX_OFFICE_CELLS: usize = 2_000;

/// What a clipboard representation carries.
#[allow(dead_code)] // Matrix data: no live route reads raw platform names yet (see the gaps in H40).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Representation {
    Html,
    Rtf,
    Csv,
    Picture,
    Text,
    FileUri,
}

/// The clipboard names Office and the desktop platforms use for each representation.
///
/// Only Linux (MIME types) was checked on this machine. The Windows and macOS names are the
/// platform's documented formats, not captured from a copy, so the matrix is validation data and
/// test notes, never evidence that a platform works. Record the real names when a platform is
/// tested.
#[allow(dead_code)] // Matrix data: checked by tests until a raw-read route consumes it.
pub const MIME_MATRIX: [(&str, Representation); 13] = [
    // Windows clipboard format names.
    ("HTML Format", Representation::Html),
    ("Rich Text Format", Representation::Rtf),
    ("Csv", Representation::Csv),
    ("Art::GVML ClipFormat", Representation::Picture),
    // macOS pasteboard type identifiers.
    ("public.html", Representation::Html),
    ("public.rtf", Representation::Rtf),
    ("public.png", Representation::Picture),
    ("public.utf8-plain-text", Representation::Text),
    ("public.file-url", Representation::FileUri),
    // Linux and other MIME-based clipboards.
    ("text/html", Representation::Html),
    ("text/plain", Representation::Text),
    ("image/png", Representation::Picture),
    ("text/uri-list", Representation::FileUri),
];

/// The representation a clipboard type name stands for, when the matrix knows the name.
/// Case-insensitive: platforms differ in case for the same format.
#[allow(dead_code)] // Matrix lookup: checked by tests until a raw-read route consumes it.
pub fn representation(name: &str) -> Option<Representation> {
    MIME_MATRIX
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, rep)| *rep)
}

/// The Office application that wrote an HTML fragment, from the ProgId it carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficeApp {
    Excel,
    PowerPoint,
    Word,
}

/// Office writes the program's ProgId into the fragment's meta tag.
pub fn source_app(html: &str) -> Option<OfficeApp> {
    let lower = html.to_ascii_lowercase();
    if lower.contains("excel.sheet") {
        Some(OfficeApp::Excel)
    } else if lower.contains("powerpoint.show") {
        Some(OfficeApp::PowerPoint)
    } else if lower.contains("word.document") {
        Some(OfficeApp::Word)
    } else {
        None
    }
}

/// A validated table selection: the sanitized fragment, its source and its cell count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSelection {
    pub html: String,
    pub app: Option<OfficeApp>,
    pub cells: usize,
}

/// The status line for a pasted table: where it came from and how many cells it has.
pub fn describe(selection: &TableSelection) -> String {
    let from = match selection.app {
        Some(OfficeApp::Excel) => "Excel table",
        Some(OfficeApp::PowerPoint) => "PowerPoint table",
        Some(OfficeApp::Word) => "Word table",
        None => "Table",
    };
    format!("Pasted {from} ({} cells)", selection.cells)
}

/// Counts opening tags named one of `names` (lowercase), so `<th` does not match `<thead`.
fn count_tags(lower: &str, names: &[&str]) -> usize {
    let bytes = lower.as_bytes();
    let mut count = 0;
    for (at, _) in lower.match_indices('<') {
        for name in names {
            let end = at + 1 + name.len();
            if lower[at + 1..].starts_with(name)
                && matches!(
                    bytes.get(end),
                    Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')
                )
            {
                count += 1;
            }
        }
    }
    count
}

/// Sanitizes an HTML clipboard fragment and accepts it only when it is one table with cells and
/// at most `MAX_OFFICE_CELLS` cells. Returns the sanitized fragment for the table importer, which
/// reads cells from it. Everything else is an error with a reason for the diagnostic.
pub fn table_html(html: &str) -> Result<TableSelection, String> {
    let clean = rune::clipboard::sanitize_html(html);
    let lower = clean.to_ascii_lowercase();
    match count_tags(&lower, &["table"]) {
        0 => return Err("The copied HTML has no table".into()),
        1 => {}
        _ => return Err("The copied selection has more than one table".into()),
    }
    let cells = count_tags(&lower, &["td", "th"]);
    if cells == 0 {
        return Err("The copied table has no cells".into());
    }
    if cells > MAX_OFFICE_CELLS {
        return Err(format!(
            "The copied table has {cells} cells; the limit is {MAX_OFFICE_CELLS}. Copy a smaller range"
        ));
    }
    Ok(TableSelection {
        app: source_app(html),
        cells,
        html: clean,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_matrix_names_resolve_regardless_of_case() {
        assert_eq!(representation("HTML Format"), Some(Representation::Html));
        assert_eq!(representation("text/HTML"), Some(Representation::Html));
        assert_eq!(representation("public.png"), Some(Representation::Picture));
        assert_eq!(
            representation("Embed Source"),
            None,
            "OLE is not a representation"
        );
    }

    #[test]
    fn a_single_table_is_accepted_with_its_cells_counted() {
        let html = "<meta name=ProgId content=Excel.Sheet><table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>";
        let ok = table_html(html).unwrap();
        assert_eq!(ok.cells, 4);
        assert_eq!(ok.app, Some(OfficeApp::Excel));
    }

    #[test]
    fn head_and_body_sections_are_not_counted_as_cells() {
        let html =
            "<table><thead><tr><th>A</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table>";
        assert_eq!(table_html(html).unwrap().cells, 2);
    }

    #[test]
    fn several_tables_are_refused_rather_than_merged() {
        let html = "<table><tr><td>1</td></tr></table><table><tr><td>2</td></tr></table>";
        assert_eq!(
            table_html(html).unwrap_err(),
            "The copied selection has more than one table"
        );
    }

    #[test]
    fn a_fragment_without_a_table_or_cells_is_refused() {
        assert!(table_html("<p>just prose</p>").is_err());
        assert!(table_html("<table></table>").is_err());
    }

    #[test]
    fn a_table_over_the_cell_limit_says_how_to_narrow_it() {
        let row = "<tr><td>x</td><td>x</td></tr>";
        let html = format!("<table>{}</table>", row.repeat(MAX_OFFICE_CELLS / 2 + 1));
        let error = table_html(&html).unwrap_err();
        assert!(error.contains("Copy a smaller range"), "{error}");
        let at_limit = format!("<table>{}</table>", row.repeat(MAX_OFFICE_CELLS / 2));
        assert_eq!(table_html(&at_limit).unwrap().cells, MAX_OFFICE_CELLS);
    }

    #[test]
    fn active_content_is_sanitized_before_the_table_is_read() {
        let html = "<table><tr><td>1<script>alert(1)</script></td></tr></table>";
        let clean = table_html(html).unwrap().html.to_ascii_lowercase();
        assert!(!clean.contains("<script"), "{clean}");
    }
}
