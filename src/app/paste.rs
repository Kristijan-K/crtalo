//! Pasting what is not our own clipboard format: text and HTML go through `import`, pictures and
//! files are stored beside the drawing, and the chooser beside a paste offers the other readings
//! of the same text.
use super::command::Tool;
use super::doc_import::bridge::SourceFormat;
use super::office_clipboard;
use super::paste_route::{self, Forms, PasteAsTarget, Route};
use super::{AppState, Modal};
use crate::chart::Kind;
use crate::doc_import::extensions as ext;
use crate::export;
use crate::import::{self, Format, Imported, Options};
use crate::scene::{Author, DiagramLang, Element, Hand, ImageData};
use base64::Engine as _;
use rune::{ClipboardContent, FileDialogOptions, Tx};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Longest plain text pasted at once; the importer has its own, larger, limit for structured text.
const MAX_PASTED_TEXT: usize = 20_000;
/// Largest file read from a paste or a drop; pictures are checked again when stored.
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// The text of a delimited file that is dropped alone, so its chooser can read it again.
fn table_file(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    TABLE_EXTENSIONS
        .contains(&extension.as_str())
        .then(|| read_text(path, MAX_CODE_BYTES).ok())
        .flatten()
}

/// Largest source file pasted as a code card.
const MAX_CODE_BYTES: u64 = 500_000;
const PICTURE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "svg"];
const MARKDOWN_EXTENSIONS: [&str; 2] = ["md", "markdown"];
/// Plain text files: a Markdown note that shows its text exactly as written.
const TEXT_EXTENSIONS: [&str; 3] = ["txt", "log", "text"];
/// Delimited tables, imported as editable tables.
const TABLE_EXTENSIONS: [&str; 2] = ["csv", "tsv"];
const CODE_EXTENSIONS: [&str; 26] = [
    "rs", "py", "js", "jsx", "ts", "tsx", "go", "c", "h", "cc", "cpp", "hpp", "java", "kt", "cs",
    "swift", "rb", "php", "sh", "sql", "toml", "yaml", "yml", "json", "html", "css",
];
/// How long the chooser stays up after a paste.
pub const CHOOSER_LIFETIME: Duration = Duration::from_secs(8);
/// Dropped files are laid out in rows of this many, with this gap in world units.
const FILES_PER_ROW: usize = 4;
const FILE_GAP: f32 = 24.0;

/// The last foreign paste and the other ways it could have been read.
#[derive(Clone, Debug)]
pub struct PasteChoice {
    /// The document revision the paste left behind. The chooser only applies while nothing has
    /// been edited since.
    pub revision: u64,
    pub text: String,
    /// Where the paste was centred, in world coordinates.
    pub at: [f32; 2],
    /// The editable diagram block reading, when the paste is Mermaid or D2 source.
    pub block: Option<DiagramLang>,
    /// The loose-shapes reading, when the paste offers one: "Shapes", "Table", "Chart" or "Timeline".
    pub shapes: Option<Format>,
    /// Whether the rows have a numeric column, so the chooser offers Bar, Line, Pie and Scatter.
    pub chart: bool,
    /// Whether the text reads as Markdown or is a Markdown table: offered as "Markdown".
    pub markdown: bool,
    pub chosen: Format,
    pub shown: Instant,
    /// The elements the current reading put in the document.
    pub ids: Vec<String>,
    /// Whether `text` is the sanitized HTML of a copied table, not plain text. Its only reading is
    /// the table, so the chooser offers no text or code rows for it.
    pub from_html: bool,
}

impl PasteChoice {
    /// The rows of the chooser: label and the format it imports as.
    pub fn alternatives(&self) -> Vec<(&'static str, Format)> {
        let mut rows = Vec::new();
        if let Some(lang) = self.block {
            rows.push(("Diagram block", Format::DiagramBlock(lang)));
        }
        if let Some((label, format)) = native_uml_reading(&self.text) {
            rows.push((label, format));
        }
        if let Some(shapes) = self.shapes {
            rows.push((self.shapes_label(), shapes));
        }
        if self.from_html {
            return rows;
        }
        if self.chart {
            for kind in [Kind::Bar, Kind::Line, Kind::Pie, Kind::Scatter] {
                rows.push((chart_row(kind), Format::Chart(Some(kind))));
            }
        }
        if self.offers_picture() {
            rows.push(("Picture", Format::Picture));
        }
        if self.markdown {
            rows.push(("Markdown", Format::Markdown));
        }
        rows.push(("Code", Format::Code));
        rows.push(("Text", Format::Text));
        rows
    }

    /// The label of the loose-shapes row: a table is a table, a timeline is a timeline.
    fn shapes_label(&self) -> &'static str {
        match self.shapes {
            Some(Format::Timeline) => "Timeline",
            Some(Format::Table) => "Table",
            _ => "Shapes",
        }
    }

    /// The row that a format belongs to, so Prose and Url show as Text.
    pub fn row_of(format: Format) -> &'static str {
        match format {
            Format::DiagramBlock(_) => "Diagram block",
            Format::UmlClasses => "UML classes",
            Format::UmlSequence => "UML sequence",
            Format::Picture => "Picture",
            Format::Timeline => "Timeline",
            Format::Markdown => "Markdown",
            Format::Code => "Code",
            Format::Text | Format::Prose | Format::Url => "Text",
            Format::Chart(Some(kind)) => chart_row(kind),
            Format::Chart(None) => "Chart",
            _ => "Shapes",
        }
    }

    /// The row the chooser highlights for a format: the diagram row takes the label it is offered under.
    pub fn current_row(&self, format: Format) -> &'static str {
        if Some(format) == self.shapes {
            self.shapes_label()
        } else {
            Self::row_of(format)
        }
    }

    pub fn expired(&self) -> bool {
        self.shown.elapsed() >= CHOOSER_LIFETIME
    }

    /// A Mermaid diagram that cannot become shapes, or an SVG, can be drawn as a picture.
    pub fn offers_picture(&self) -> bool {
        self.shapes == Some(Format::Svg)
            || (self.shapes.is_none()
                && import::mermaid_kind(&self.text).is_some()
                && rune_kit::mermaid::supported(&self.text))
    }
}

/// The explicit native UML reading for a Mermaid class or sequence paste, beside the editable
/// diagram block (default) and the loose Shapes reading.
fn native_uml_reading(text: &str) -> Option<(&'static str, Format)> {
    match import::mermaid_kind(text) {
        Some("class diagram") => Some(("UML classes", Format::UmlClasses)),
        Some("sequence diagram") => Some(("UML sequence", Format::UmlSequence)),
        _ => None,
    }
}

/// The chooser's label for a chart type.
fn chart_row(kind: Kind) -> &'static str {
    match kind {
        Kind::Bar => "Bar",
        Kind::Line => "Line",
        Kind::Pie => "Pie",
        Kind::Scatter => "Scatter",
        _ => "Chart",
    }
}

/// Whether a Mermaid text is a pie or an xychart, which become a native chart rather than shapes.
fn is_mermaid_chart(text: &str) -> bool {
    matches!(import::mermaid_kind(text), Some("pie chart" | "XY chart"))
}

/// The diagram block and loose-shapes rows a paste reading offers, when it is one.
fn diagram_choices(format: Format) -> (Option<DiagramLang>, Option<Format>) {
    match format {
        Format::DiagramBlock(lang) => (
            Some(lang),
            Some(match lang {
                DiagramLang::Mermaid => Format::Mermaid,
                DiagramLang::D2 => Format::DiagramShapes(DiagramLang::D2),
            }),
        ),
        Format::DiagramShapes(lang) => (Some(lang), Some(Format::DiagramShapes(lang))),
        Format::UmlClasses | Format::UmlSequence => {
            (Some(DiagramLang::Mermaid), Some(Format::Mermaid))
        }
        Format::Mermaid => (None, Some(Format::Mermaid)),
        other if is_diagram(other) => (None, Some(other)),
        _ => (None, None),
    }
}

/// Diagram formats: they become shapes, arrows and frames rather than text or code.
pub fn is_diagram(format: Format) -> bool {
    matches!(
        format,
        Format::DiagramBlock(_)
            | Format::DiagramShapes(_)
            | Format::UmlClasses
            | Format::UmlSequence
            | Format::Mermaid
            | Format::Sql
            | Format::Table
            | Format::Compose
            | Format::Excalidraw
            | Format::Svg
            | Format::OpenApi
            | Format::Crtalo
    )
}

/// A Mermaid source that cannot become shapes: a code card with lang "mermaid", titled with the
/// diagram word (`pie`, `gantt`, ...). It is a stand-in until a real picture is rendered.
fn mermaid_card(text: &str, options: &Options) -> Result<Imported, String> {
    let mut imported = import::import(Format::Code, text, options)?;
    let word: String = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```") && !l.starts_with("~~~"))
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("diagram")
        .chars()
        .take(24)
        .collect();
    for e in &mut imported.elements {
        if let Some(code) = e.code.as_mut() {
            code.lang = Some("mermaid".into());
            code.title = Some(format!("Mermaid {word}"));
        }
    }
    Ok(imported)
}

/// Lay out groups of elements in rows, each group's top-left at its cell, and centre the whole
/// block on `at`. Nothing in the groups overlaps another group.
fn arrange(groups: Vec<Vec<Element>>, at: [f32; 2]) -> Vec<Element> {
    let per_row = FILES_PER_ROW.min(groups.len()).max(1);
    let mut out = Vec::new();
    let (mut x, mut y, mut row_height) = (0.0_f32, 0.0_f32, 0.0_f32);
    for (index, mut group) in groups.into_iter().enumerate() {
        if index > 0 && index % per_row == 0 {
            x = 0.0;
            y += row_height + FILE_GAP;
            row_height = 0.0;
        }
        let [left, top, right, bottom] = bounds(&group);
        for e in &mut group {
            e.x += x - left;
            e.y += y - top;
        }
        x += right - left + FILE_GAP;
        row_height = row_height.max(bottom - top);
        out.extend(group);
    }
    let [left, top, right, bottom] = bounds(&out);
    let (dx, dy) = (at[0] - (left + right) / 2.0, at[1] - (top + bottom) / 2.0);
    for e in &mut out {
        e.x += dx;
        e.y += dy;
    }
    out
}

/// Left, top, right and bottom of a group of elements.
fn bounds(elements: &[Element]) -> [f32; 4] {
    elements.iter().fold(
        [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ],
        |[l, t, r, b], e| [l.min(e.x), t.min(e.y), r.max(e.x + e.w), b.max(e.y + e.h)],
    )
}

impl AppState {
    pub(super) fn import_options(&self, at: [f32; 2]) -> Options {
        let paper = self.store.document.meta.paper.as_deref();
        let theme = if matches!(paper, None | Some("auto")) && self.themed() {
            let resolved = self.resolved_theme(self.system_dark.get());
            crate::render::Theme::from_chrome(&resolved.chrome)
        } else {
            crate::render::Theme::on_paper(paper, self.dark.get())
        };
        Options {
            at,
            hand: Hand::Clean,
            dark: self.dark.get(),
            theme: Some(theme),
        }
    }

    /// One reading of a text as a format. Code of a Mermaid diagram is a Mermaid card, so the
    /// chooser's Code row keeps the diagram's source together.
    fn reading(&self, format: Format, text: &str, options: &Options) -> Result<Imported, String> {
        if format == Format::Code && import::mermaid_kind(text).is_some() {
            return mermaid_card(text, options);
        }
        import::import(format, text, options)
    }

    /// The live chooser: its paste is still the newest state, its elements are all still there,
    /// and it has not run out of time.
    pub fn live_paste_choice(&self) -> Option<&PasteChoice> {
        let choice = self.paste_choice.as_ref()?;
        let present = choice
            .ids
            .iter()
            .all(|id| self.store.document.elements.iter().any(|e| &e.id == id));
        (!choice.expired() && choice.revision == self.store.revision && present).then_some(choice)
    }

    /// Drop the chooser once it no longer applies. Returns whether it was open.
    pub(super) fn prune_paste_choice(&mut self) -> bool {
        if self.paste_choice.is_some() && self.live_paste_choice().is_none() {
            self.paste_choice = None;
            return true;
        }
        false
    }

    /// Paste what another app put on the clipboard, centred on `at`. Every form is classified
    /// before anything is read (see `paste_route`): a stale window copy only fills a genuinely
    /// empty clipboard, a document never loses to its preview picture, and a structured HTML
    /// table is read from its own fragment.
    pub fn paste_foreign(&mut self, content: &ClipboardContent, at: [f32; 2], tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.paste_seq = self.paste_seq.wrapping_add(1);
        let forms = Forms::of(content, false, !self.copied.is_empty());
        match paste_route::classify(&forms) {
            Route::WindowCopy => {
                let copied = self.copied.clone();
                self.paste_elements(copied, at);
            }
            // A document file opens the Import window when a backend is installed (normally done
            // earlier in `handle_paste_content`; repeated here for direct paste_foreign callers).
            // A preview picture that came with the file is never pasted in its place. Without a
            // backend, `paste_files` reports the named diagnostic.
            Route::Document => {
                if !self.route_pasted_document(content.files()) {
                    self.paste_files(content.files(), at);
                }
            }
            Route::Files => self.paste_files(content.files(), at),
            Route::HtmlTable => {
                let html = content.html().unwrap_or_default();
                self.paste_html_table(html, at, tx);
            }
            Route::SvgMime => self.paste_svg_mime(content, at, tx),
            Route::Picture => {
                if let Some(image) = content.image() {
                    self.place_picture(image.png(), at);
                } else if let Some(html) = content.html().map(str::trim).filter(|h| !h.is_empty())
                    && let Some((mime, bytes)) = paste_route::extract_single_html_data_image(html)
                {
                    if mime == "image/svg+xml"
                        && let Ok(text) = std::str::from_utf8(&bytes)
                        && let Some(svg_str) = import::extract_svg(text)
                        && self.place_svg_picture(svg_str, at, tx)
                    {
                        return;
                    }
                    self.place_picture(&bytes, at);
                } else if let Some(mime) = paste_route::offered_raster_mime(content) {
                    self.paste_raster_mime(content, &mime, at, tx);
                }
            }
            Route::Text => self.paste_text(content, at, tx),
            Route::HtmlDoc => {
                let html = content.html().unwrap_or_default();
                self.paste_html_doc(html, at);
            }
            Route::Unrecognized => {
                let html_reason = content
                    .html()
                    .map(str::trim)
                    .filter(|h| !h.is_empty())
                    .and_then(|html| office_clipboard::table_html(html).err());
                self.error =
                    Some(html_reason.unwrap_or_else(|| {
                        "The clipboard holds nothing this drawing can read".into()
                    }));
            }
            Route::Nothing | Route::Native => {}
        }
    }

    fn place_svg_picture(&mut self, svg_str: &str, at: [f32; 2], tx: &mut Tx) -> bool {
        let Ok(mut e) = self.picture_element(svg_str.as_bytes(), 1.0) else {
            return false;
        };
        e.x = at[0] - e.w / 2.0;
        e.y = at[1] - e.h / 2.0;
        let ids = self.add_elements(vec![e], Vec::new());
        if ids.is_empty() {
            return false;
        }
        self.paste_choice = Some(PasteChoice {
            revision: self.store.revision,
            text: svg_str.to_owned(),
            at,
            block: None,
            shapes: Some(Format::Svg),
            chart: false,
            markdown: false,
            chosen: Format::Picture,
            shown: Instant::now(),
            ids,
            from_html: false,
        });
        tx.wake_after(CHOOSER_LIFETIME);
        true
    }

    fn paste_svg_mime(&mut self, content: &ClipboardContent, at: [f32; 2], tx: &mut Tx) {
        let Some(mime) = paste_route::offered_svg_mime(content) else {
            return;
        };
        if let Some(bytes) = content.custom_type(&mime) {
            if let Ok(text) = std::str::from_utf8(bytes)
                && let Some(svg_str) = import::extract_svg(text)
                && self.place_svg_picture(svg_str, at, tx)
            {
                return;
            }
            if let Some(image) = content.image() {
                self.place_picture(image.png(), at);
            } else {
                self.place_picture(bytes, at);
            }
            return;
        }
        let seq = self.paste_seq;
        let fallback_png = content.image().map(|i| i.png().to_vec());
        tx.read_clipboard_format(mime, move |s: &mut AppState, bytes, tx| {
            if s.paste_seq != seq || s.gesture.is_some() || s.modal != Modal::None {
                return;
            }
            if let Some(bytes) = bytes
                && let Ok(text) = std::str::from_utf8(&bytes)
                && let Some(svg_str) = import::extract_svg(text)
                && s.place_svg_picture(svg_str, at, tx)
            {
                return;
            }
            if let Some(png) = fallback_png {
                s.place_picture(&png, at);
            }
        });
    }

    fn paste_raster_mime(
        &mut self,
        content: &ClipboardContent,
        mime: &str,
        at: [f32; 2],
        tx: &mut Tx,
    ) {
        if let Some(bytes) = content.custom_type(mime) {
            self.place_picture(bytes, at);
            return;
        }
        let seq = self.paste_seq;
        tx.read_clipboard_format(mime.to_owned(), move |s: &mut AppState, bytes, _tx| {
            if s.paste_seq != seq || s.gesture.is_some() || s.modal != Modal::None {
                return;
            }
            if let Some(bytes) = bytes {
                s.place_picture(&bytes, at);
            }
        });
    }

    fn stage_ext_assets(&self, assets: &[ext::Asset]) -> Result<(), String> {
        for asset in assets {
            self.assets
                .add_bytes(&asset.bytes)
                .map_err(|e| format!("Cannot store pasted image: {e}"))?;
        }
        Ok(())
    }

    fn stage_ext_unit(&mut self, unit: ext::ReadUnit, at: [f32; 2]) -> Vec<String> {
        if unit.elements.is_empty() {
            return Vec::new();
        }
        if let Err(e) = self.stage_ext_assets(&unit.assets) {
            self.error = Some(e);
            return Vec::new();
        }
        let shift = Self::centroid_shift(&unit.elements, at);
        let mut elements = Self::remap_elements(&unit.elements, shift);
        let theme = self.doc_import_theme();
        crate::contrast::adapt_imported_elements(&mut elements, &theme);
        let warnings = unit
            .warnings
            .into_iter()
            .map(|w| w.detail)
            .filter(|d| !d.is_empty())
            .collect();
        self.add_elements(elements, warnings)
    }

    fn paste_html_doc(&mut self, html: &str, at: [f32; 2]) {
        if let Ok(units) = ext::read_text(ext::Format::Html, html, &Default::default()) {
            if units.len() == 1 && !units[0].elements.is_empty() {
                let unit = units.into_iter().next().unwrap();
                if !self.stage_ext_unit(unit, at).is_empty() {
                    return;
                }
            } else if units.len() > 1 && self.doc_import.backend.available() {
                self.doc_import_begin_bytes(
                    "clipboard.html".into(),
                    SourceFormat::Html,
                    html.as_bytes().to_vec(),
                );
                return;
            }
        }
        self.error = Some("The clipboard holds nothing this drawing can read".into());
    }

    fn stage_crtalo_embedded_assets(&self, text: &str) {
        let Ok(doc) = serde_json::from_str::<crate::scene::Document>(text) else {
            return;
        };
        for (name, encoded) in &doc.embedded_assets {
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
                continue;
            };
            if bytes.len() as u64 <= crate::assets::MAX_BYTES
                && crate::assets::matches_name(name, &bytes)
            {
                let _ = self.assets.add_bytes(&bytes);
            }
        }
    }

    /// Plain text (and HTML beside it) read as the best of its readings. Structured text is read
    /// whole; prose is cut to the plain-text limit, and the status says so.
    fn paste_text(&mut self, content: &ClipboardContent, at: [f32; 2], tx: &mut Tx) {
        let full = content.text().trim();
        if let Some(ext_fmt) = ext::sniff(full) {
            match ext_fmt {
                ext::Format::Drawio => {
                    if let Ok(units) =
                        ext::read_text(ext::Format::Drawio, full, &Default::default())
                    {
                        if units.len() == 1 && !units[0].elements.is_empty() {
                            let unit = units.into_iter().next().unwrap();
                            if !self.stage_ext_unit(unit, at).is_empty() {
                                return;
                            }
                        } else if units.len() > 1 && self.doc_import.backend.available() {
                            self.doc_import_begin_bytes(
                                "clipboard.drawio".into(),
                                SourceFormat::Drawio,
                                full.as_bytes().to_vec(),
                            );
                            return;
                        }
                    }
                }
                ext::Format::Marp if self.doc_import.backend.available() => {
                    self.doc_import_begin_bytes(
                        "clipboard.md".into(),
                        SourceFormat::Marp,
                        full.as_bytes().to_vec(),
                    );
                    return;
                }
                ext::Format::Ipynb if self.doc_import.backend.available() => {
                    self.doc_import_begin_bytes(
                        "clipboard.ipynb".into(),
                        SourceFormat::Ipynb,
                        full.as_bytes().to_vec(),
                    );
                    return;
                }
                _ => {}
            }
        }
        // The HTML table route already handled a valid HTML table; a fragment that failed
        // validation must not make plain prose look like a table. Plain text that itself holds
        // HTML table markup is still detected from the text alone.
        let candidates = import::detect(full, None);
        if candidates.first().map(|c| c.format) == Some(Format::Svg)
            && let Some(svg_str) = import::extract_svg(full)
            && self.place_svg_picture(svg_str, at, tx)
        {
            return;
        }
        if candidates.first().map(|c| c.format) == Some(Format::Picture)
            && let Some((mime, bytes)) = import::decode_data_image_uri(full)
        {
            let e = match self.picture_element(&bytes, 1.0) {
                Ok(mut e) => {
                    e.x = at[0] - e.w / 2.0;
                    e.y = at[1] - e.h / 2.0;
                    e
                }
                Err(message) => {
                    self.error = Some(message);
                    return;
                }
            };
            let ids = self.add_elements(vec![e], Vec::new());
            if ids.is_empty() {
                return;
            }
            let is_svg = mime == "image/svg+xml";
            let text = if is_svg {
                String::from_utf8(bytes).unwrap_or_else(|_| full.to_owned())
            } else {
                full.to_owned()
            };
            self.paste_choice = Some(PasteChoice {
                revision: self.store.revision,
                text,
                at,
                block: None,
                shapes: is_svg.then_some(Format::Svg),
                chart: false,
                markdown: false,
                chosen: Format::Picture,
                shown: Instant::now(),
                ids,
                from_html: false,
            });
            tx.wake_after(CHOOSER_LIFETIME);
            return;
        }
        let structured = candidates
            .first()
            .is_some_and(|c| paste_route::is_structured(c.format));
        let truncated = !structured && full.chars().count() > MAX_PASTED_TEXT;
        let text: String = if structured {
            full.to_owned()
        } else {
            full.chars().take(MAX_PASTED_TEXT).collect()
        };
        if text.is_empty() {
            return;
        }
        let options = self.import_options(at);
        // The first candidate that imports wins. A Mermaid text that cannot be drawn does not fall
        // through to a sentence reading: it becomes a Mermaid card below.
        let mut found = None;
        for candidate in &candidates {
            if candidate.format == Format::Excalidraw
                && let Ok(units) =
                    ext::read_text(ext::Format::Excalidraw, &text, &Default::default())
                && units.len() == 1
                && !units[0].elements.is_empty()
            {
                let unit = units.into_iter().next().unwrap();
                if let Err(e) = self.stage_ext_assets(&unit.assets) {
                    self.error = Some(e);
                    return;
                }
                let shift = Self::centroid_shift(&unit.elements, at);
                let mut elements = Self::remap_elements(&unit.elements, shift);
                let theme = self.doc_import_theme();
                crate::contrast::adapt_imported_elements(&mut elements, &theme);
                let warnings = unit
                    .warnings
                    .into_iter()
                    .map(|w| w.detail)
                    .filter(|d| !d.is_empty())
                    .collect();
                found = Some((Format::Excalidraw, Imported { elements, warnings }));
                break;
            }
            // Supported Mermaid pastes default to an editable diagram block; the loose-shapes
            // reading stays available from the chooser. Kinds the block cannot read keep the
            // old loose import (which fails to the Mermaid card below).
            if candidate.format == Format::Mermaid {
                let block = Format::DiagramBlock(DiagramLang::Mermaid);
                if let Ok(imported) = self.reading(block, &text, &options) {
                    found = Some((block, imported));
                    break;
                }
                if let Ok(imported) = self.reading(Format::Mermaid, &text, &options) {
                    found = Some((Format::Mermaid, imported));
                    break;
                }
                break;
            }
            if let Ok(imported) = self.reading(candidate.format, &text, &options) {
                if candidate.format == Format::Crtalo {
                    self.stage_crtalo_embedded_assets(&text);
                }
                found = Some((candidate.format, imported));
                break;
            }
        }
        let found = found.or_else(|| {
            let first = if import::mermaid_kind(&text).is_some() {
                Format::Code
            } else {
                Format::Text
            };
            [first, Format::Text].into_iter().find_map(|format| {
                self.reading(format, &text, &options)
                    .ok()
                    .map(|imported| (format, imported))
            })
        });
        let Some((format, imported)) = found else {
            self.error = Some("This text cannot be pasted".into());
            return;
        };
        let (block, shapes) = diagram_choices(format);
        let ids = self.add_imported(imported);
        if ids.is_empty() {
            return;
        }
        if truncated {
            self.status = format!(
                "Only the first {MAX_PASTED_TEXT} characters were pasted; copy less text to paste it all"
            );
        }
        self.paste_choice = Some(PasteChoice {
            revision: self.store.revision,
            markdown: import::markdown_offered(&text),
            chart: import::chart_offered(&text) && !is_mermaid_chart(&text),
            text,
            at,
            block,
            shapes,
            chosen: format,
            shown: Instant::now(),
            ids,
            from_html: false,
        });
        tx.wake_after(CHOOSER_LIFETIME);
    }

    /// A structured HTML table. The table is read from the sanitized fragment itself (never from
    /// a plain-text fallback), as one step, and the chooser keeps the fragment so the table can
    /// be read again. Refusals are reported with their reason.
    fn paste_html_table(&mut self, html: &str, at: [f32; 2], tx: &mut Tx) {
        let selection = match office_clipboard::table_html(html) {
            Ok(selection) => selection,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let options = self.import_options(at);
        let imported = match import::import(Format::Table, &selection.html, &options) {
            Ok(imported) => imported,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let note = office_clipboard::describe(&selection);
        if self.record_reading(selection.html, at, Format::Table, imported, true, tx) {
            self.status = note;
        }
    }

    /// Paste a text as a format the caller asked for (Paste as…). Unlike the routed paste, the
    /// format is fixed, so a reading that fails is reported rather than replaced by another one.
    fn paste_text_as(&mut self, text: String, format: Format, at: [f32; 2], tx: &mut Tx) {
        let options = self.import_options(at);
        match self.reading(format, &text, &options) {
            Ok(imported) => {
                self.record_reading(text, at, format, imported, false, tx);
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Put a reading in the document as one step and record it for the chooser.
    fn record_reading(
        &mut self,
        text: String,
        at: [f32; 2],
        format: Format,
        imported: Imported,
        from_html: bool,
        tx: &mut Tx,
    ) -> bool {
        let (block, shapes) = diagram_choices(format);
        let markdown = !from_html && import::markdown_offered(&text);
        let chart = !from_html && import::chart_offered(&text) && !is_mermaid_chart(&text);
        let ids = self.add_imported(imported);
        if ids.is_empty() {
            return false;
        }
        self.paste_choice = Some(PasteChoice {
            revision: self.store.revision,
            text,
            at,
            block,
            shapes,
            chart,
            markdown,
            chosen: format,
            shown: Instant::now(),
            ids,
            from_html,
        });
        tx.wake_after(CHOOSER_LIFETIME);
        true
    }

    /// Edit → Paste as…: the clipboard read as `target`. Only a representation that is present is
    /// read; a missing one is reported, never replaced by another reading.
    pub(crate) fn paste_as(
        &mut self,
        content: &ClipboardContent,
        target: PasteAsTarget,
        at: [f32; 2],
        tx: &mut Tx,
    ) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let text = content.text().trim();
        match target {
            PasteAsTarget::Picture => {
                if paste_route::offered_svg_mime(content).is_some() {
                    self.paste_svg_mime(content, at, tx);
                } else if let Some(image) = content.image() {
                    self.place_picture(image.png(), at);
                } else if let Some(mime) = paste_route::offered_raster_mime(content) {
                    self.paste_raster_mime(content, &mime, at, tx);
                } else if let Some(svg_str) = import::extract_svg(text) {
                    if !self.place_svg_picture(svg_str, at, tx) {
                        self.error = Some("The clipboard has no picture".into());
                    }
                } else if let Some((_mime, bytes)) = import::decode_data_image_uri(text) {
                    self.place_picture(&bytes, at);
                } else if let Some(html) = content.html().map(str::trim).filter(|h| !h.is_empty())
                    && let Some((_mime, bytes)) = paste_route::extract_single_html_data_image(html)
                {
                    self.place_picture(&bytes, at);
                } else {
                    self.error = Some("The clipboard has no picture".into());
                }
            }
            PasteAsTarget::Table => {
                if let Some(html) = content.html().map(str::trim).filter(|h| !h.is_empty()) {
                    match office_clipboard::table_html(html) {
                        Ok(_) => {
                            self.paste_html_table(html, at, tx);
                            return;
                        }
                        Err(reason) if !paste_route::offers_table(content) => {
                            self.error = Some(reason);
                            return;
                        }
                        Err(_) => {}
                    }
                }
                if text.is_empty() {
                    self.error = Some("The clipboard has no table".into());
                } else if paste_route::offers_table(content) {
                    self.paste_text_as(text.to_owned(), Format::Table, at, tx);
                } else {
                    self.error = Some("The clipboard has no table".into());
                }
            }
            PasteAsTarget::Text | PasteAsTarget::Code => {
                if text.is_empty() {
                    self.error = Some("The clipboard has no plain text".into());
                    return;
                }
                let format = if target == PasteAsTarget::Code {
                    Format::Code
                } else {
                    Format::Text
                };
                let capped: String = text.chars().take(MAX_PASTED_TEXT).collect();
                self.paste_text_as(capped, format, at, tx);
            }
        }
    }

    /// Commit elements as one step, select them, and return their ids.
    fn add_elements(&mut self, elements: Vec<Element>, warnings: Vec<String>) -> Vec<String> {
        let ids: Vec<String> = elements.iter().map(|e| e.id.clone()).collect();
        let mut next = self.store.document.clone();
        next.elements.extend(elements);
        if next.validate().is_err() {
            self.error = Some("Imported content is invalid".into());
            return Vec::new();
        }
        if !self.commit(next) {
            return Vec::new();
        }
        self.select_added(&ids, warnings);
        ids
    }

    /// Select what a step added and show its warnings.
    fn select_added(&mut self, ids: &[String], warnings: Vec<String>) {
        self.selected = ids.to_vec();
        self.tool = Tool::Select;
        if !warnings.is_empty() {
            self.status = warnings.join(" ");
        }
    }

    /// Swap the paste's own step for `elements` as one step. The replacement is built and
    /// validated on top of the document before the paste, so a reading that does not fit leaves
    /// the paste in place and only shows the error. Returns the ids of the replacement, or nothing
    /// when it was not applied.
    fn replace_paste_step(&mut self, elements: Vec<Element>, warnings: Vec<String>) -> Vec<String> {
        let Some(mut next) = self.store.undo_target().cloned() else {
            return Vec::new();
        };
        // Undo keeps the current view, so the replacement does too.
        next.viewport = self.store.document.viewport.clone();
        let ids: Vec<String> = elements.iter().map(|e| e.id.clone()).collect();
        next.elements.extend(elements);
        if next.validate().is_err() {
            self.error = Some("Imported content is invalid".into());
            return Vec::new();
        }
        let selected = std::mem::take(&mut self.selected);
        self.store.undo();
        if !self.commit(next) {
            // The replacement was refused: put the paste's own step back as it was.
            self.store.redo();
            self.selected = selected;
            return Vec::new();
        }
        self.select_added(&ids, warnings);
        ids
    }

    fn add_imported(&mut self, imported: Imported) -> Vec<String> {
        self.add_elements(imported.elements, imported.warnings)
    }

    /// The chooser picked another reading of the last paste. The paste's own step is undone and
    /// the new reading committed in its place, so one undo goes back to before the paste.
    pub fn choose_paste(&mut self, format: Format) {
        let Some(choice) = self.live_paste_choice().cloned() else {
            return;
        };
        if choice.chosen == format {
            return;
        }
        if format == Format::Picture {
            return self.choose_picture(choice);
        }
        let options = self.import_options(choice.at);
        let imported = match self.reading(format, &choice.text, &options) {
            Ok(imported) => imported,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        self.finish_replacement(choice, format, imported.elements, imported.warnings);
    }

    /// Put a reading in place of the paste's own step. When the document refuses it, the paste
    /// stays and its chooser is kept, pointing at the restored document.
    fn finish_replacement(
        &mut self,
        choice: PasteChoice,
        format: Format,
        elements: Vec<Element>,
        warnings: Vec<String>,
    ) {
        let ids = self.replace_paste_step(elements, warnings);
        if ids.is_empty() {
            self.paste_choice = Some(PasteChoice {
                revision: self.store.revision,
                ..choice
            });
            return;
        }
        self.paste_choice = Some(PasteChoice {
            revision: self.store.revision,
            chosen: format,
            ids,
            ..choice
        });
    }

    /// The chooser's Picture row: an SVG stored as an SVG picture asset, or Mermaid text drawn to
    /// PNG, kept with its source, in place of the paste's own step, as a reading is.
    fn choose_picture(&mut self, choice: PasteChoice) {
        if choice.shapes == Some(Format::Svg) || import::extract_svg(&choice.text).is_some() {
            let svg = import::extract_svg(&choice.text).unwrap_or(&choice.text);
            let element = match self.picture_element(svg.as_bytes(), 1.0) {
                Ok(mut e) => {
                    e.x = choice.at[0] - e.w / 2.0;
                    e.y = choice.at[1] - e.h / 2.0;
                    e
                }
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            };
            self.finish_replacement(choice, Format::Picture, vec![element], Vec::new());
            return;
        }
        let dark = self.dark.get();
        let drawn = export::mermaid::render_png(&choice.text, dark)
            .and_then(|png| self.picture_for_source(&png, &choice.text, choice.at));
        let element = match drawn {
            Ok(element) => element,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        self.finish_replacement(choice, Format::Picture, vec![element], Vec::new());
    }

    /// An image element for a picture drawn from `text`, centred on `at`.
    fn picture_for_source(&self, png: &[u8], text: &str, at: [f32; 2]) -> Result<Element, String> {
        let mut e = self.picture_element(png, 1.0)?;
        if let Some(data) = e.image.as_mut() {
            data.source = Some(crate::scene::PictureSource {
                format: "mermaid".into(),
                text: text.to_owned(),
            });
        }
        e.x = at[0] - e.w / 2.0;
        e.y = at[1] - e.h / 2.0;
        Ok(e)
    }

    /// Dropped or pasted files. Pictures and code files are laid out together in one step; the
    /// rest are reported in the status line.
    pub fn paste_files(&mut self, files: &[PathBuf], at: [f32; 2]) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let share = 1.0 / (files.len() as f32).sqrt().ceil().max(1.0);
        let mut groups = Vec::new();
        let mut problems = Vec::new();
        for path in files {
            match self.file_elements(path, share) {
                Ok(group) => groups.push(group),
                Err(e) => problems.push(format!("Cannot paste {}: {e}", file_name(path))),
            }
        }
        if groups.is_empty() {
            if !problems.is_empty() {
                self.status = problems.join(" ");
            }
            return;
        }
        let elements = arrange(groups, at);
        // A single dropped table keeps its table reading, and the chooser offers charts of it.
        let table = files
            .first()
            .filter(|_| files.len() == 1)
            .and_then(|path| table_file(path));
        let ids = self.add_elements(elements, problems);
        if let (Some(text), false) = (table, ids.is_empty()) {
            self.paste_choice = Some(PasteChoice {
                revision: self.store.revision,
                text: text.clone(),
                at,
                block: None,
                shapes: Some(Format::Table),
                chart: import::chart_offered(&text),
                markdown: false,
                chosen: Format::Table,
                shown: Instant::now(),
                ids,
                from_html: false,
            });
        }
    }

    /// Where files dropped at window point `window` go, in world coordinates. A drop over one of
    /// the panels would land under it, so it goes to the nearest point of the canvas that no panel
    /// covers, or to the middle of the view when there is none.
    pub fn drop_world(&self, window: [f32; 2]) -> [f32; 2] {
        let covered = self.chrome.borrow();
        let middle = [self.canvas_size[0] / 2.0, self.canvas_size[1] / 2.0];
        let point = nearest_uncovered(window, self.canvas_size, &covered).unwrap_or(middle);
        self.screen_to_world(point[0], point[1])
    }

    /// The elements a single file becomes, at the origin; `share` is the part of the view a
    /// picture may fill.
    fn file_elements(&self, path: &Path, share: f32) -> Result<Vec<Element>, String> {
        // Recognised so it is named, never read by the picture/code paste path.
        if paste_route::is_document(path) {
            return Err(if self.doc_import.backend.available() {
                "import one document at a time".into()
            } else {
                "document import is not available yet".into()
            });
        }
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if PICTURE_EXTENSIONS.contains(&extension.as_str()) {
            let bytes = read_limited(path, MAX_FILE_BYTES)?;
            return Ok(vec![self.picture_element(&bytes, share)?]);
        }
        if MARKDOWN_EXTENSIONS.contains(&extension.as_str()) {
            let text = read_text(path, MAX_CODE_BYTES)?;
            let note = import::markdown_note(&text, &self.import_options([0.0, 0.0]), false)?;
            return Ok(note.elements);
        }
        if TEXT_EXTENSIONS.contains(&extension.as_str()) {
            let text = read_text(path, MAX_CODE_BYTES)?;
            let note = import::markdown_note(&text, &self.import_options([0.0, 0.0]), true)?;
            return Ok(note.elements);
        }
        if TABLE_EXTENSIONS.contains(&extension.as_str()) {
            let text = read_text(path, MAX_CODE_BYTES)?;
            let table = import::import(Format::Table, &text, &self.import_options([0.0, 0.0]))?;
            return Ok(table.elements);
        }
        if CODE_EXTENSIONS.contains(&extension.as_str()) {
            let text = read_text(path, MAX_CODE_BYTES)?;
            let imported = import::import(Format::Code, &text, &self.import_options([0.0, 0.0]))?;
            return Ok(imported.elements);
        }
        Err("not a picture or code file".into())
    }

    /// Store picture bytes and make an image element for them, no larger than `share` of 70% of
    /// the view. Position is left at the origin.
    fn picture_element(&self, bytes: &[u8], share: f32) -> Result<Element, String> {
        let added = self
            .assets
            .add_bytes(bytes)
            .map_err(|e| format!("The picture cannot be stored: {e}"))?;
        let [natural_w, natural_h] = added.natural;
        let zoom = self.store.document.viewport.zoom.max(0.0001);
        let room = [
            self.canvas_size[0] / zoom * 0.7 * share,
            self.canvas_size[1] / zoom * 0.7 * share,
        ];
        let fit = (room[0] / natural_w).min(room[1] / natural_h).min(1.0);
        let mut e = Element::new("image", 0.0, 0.0);
        e.w = natural_w * fit;
        e.h = natural_h * fit;
        e.image = Some(ImageData {
            asset: added.name,
            natural: added.natural,
            ..ImageData::default()
        });
        e.style.fill = "transparent".into();
        e.author = Some(Author::Import);
        Ok(e)
    }

    /// A pasted screenshot, centred on `at`.
    pub fn place_picture(&mut self, bytes: &[u8], at: [f32; 2]) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        let e = match self.picture_element(bytes, 1.0) {
            Ok(e) => e,
            Err(message) => {
                self.status = message;
                return false;
            }
        };
        self.add_picture_at(e, at)
    }

    /// The Image tool: ask the desktop portal for one picture file and place what is chosen at
    /// the pointer. The position is taken now, before the chooser opens, so the picture lands
    /// where the person was working even if they move the mouse while choosing.
    pub fn choose_image(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let at = self.cursor_world();
        tx.open_file(
            FileDialogOptions {
                title: "Place an image".into(),
                ..Default::default()
            }
            .filter("Images", &PICTURE_EXTENSIONS),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => {
                    s.import_picture(&path, at);
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    /// Read one picture file through the same size-limited, regular-file-only path as paste
    /// and drop, then place it centred on `at`. Storing it goes through the assets, so a file
    /// that only looks like a picture is refused there rather than trusted by its name.
    pub fn import_picture(&mut self, path: &Path, at: [f32; 2]) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        let e =
            read_limited(path, MAX_FILE_BYTES).and_then(|bytes| self.picture_element(&bytes, 1.0));
        match e {
            Ok(e) => self.add_picture_at(e, at),
            Err(error) => {
                self.error = Some(format!("Cannot place {}: {error}", file_name(path)));
                false
            }
        }
    }

    /// Put a finished picture element centred on `at` as one undo step.
    fn add_picture_at(&mut self, mut e: Element, at: [f32; 2]) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        e.x = at[0] - e.w / 2.0;
        e.y = at[1] - e.h / 2.0;
        !self.add_elements(vec![e], Vec::new()).is_empty()
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The text of a UTF-8 file of at most `max` bytes.
fn read_text(path: &Path, max: u64) -> Result<String, String> {
    let bytes = read_limited(path, max)?;
    String::from_utf8(bytes).map_err(|_| "not UTF-8 text".to_string())
}

/// Read a regular file of at most `max` bytes; links and folders are refused.
fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    if meta.len() > max {
        return Err("the file is too large".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err("the file is too large".into());
    }
    Ok(bytes)
}

/// The point nearest `point` inside the window (`size`) that no covering rectangle hides. Each
/// rectangle is `[left, top, right, bottom]`. Candidates are the point, its nearest point inside
/// the window, and a point just beside each rectangle's sides, level with `point`. `None` when
/// every candidate is covered.
fn nearest_uncovered(point: [f32; 2], size: [f32; 2], covered: &[[f32; 4]]) -> Option<[f32; 2]> {
    /// How far beside a panel a dropped file lands, so that it does not touch the panel's edge.
    const GAP: f32 = 4.0;
    let [w, h] = size;
    let visible = |q: [f32; 2]| {
        q[0] >= 0.0
            && q[1] >= 0.0
            && q[0] <= w
            && q[1] <= h
            && covered
                .iter()
                .all(|r| !(q[0] > r[0] && q[0] < r[2] && q[1] > r[1] && q[1] < r[3]))
    };
    let mut candidates = vec![point, [point[0].clamp(0.0, w), point[1].clamp(0.0, h)]];
    for r in covered {
        let (x, y) = (point[0].clamp(r[0], r[2]), point[1].clamp(r[1], r[3]));
        candidates.extend([
            [r[0] - GAP, y],
            [r[2] + GAP, y],
            [x, r[1] - GAP],
            [x, r[3] + GAP],
        ]);
    }
    let distance = |q: &[f32; 2]| (q[0] - point[0]).powi(2) + (q[1] - point[1]).powi(2);
    candidates
        .into_iter()
        .filter(|q| visible(*q))
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

#[cfg(test)]
mod drop_placement_tests {
    use super::nearest_uncovered;

    #[test]
    fn a_point_that_no_panel_covers_is_kept() {
        let panels = [[20.0, 20.0, 240.0, 90.0]];
        assert_eq!(
            nearest_uncovered([600.0, 400.0], [1200.0, 800.0], &panels),
            Some([600.0, 400.0])
        );
    }

    #[test]
    fn a_point_under_a_panel_moves_to_the_nearest_side_of_it() {
        // Over the toolbar, nearer its top edge: the point just above it, still in the window.
        let toolbar = [[290.0, 22.0, 910.0, 62.0]];
        let point = nearest_uncovered([600.0, 40.0], [1200.0, 800.0], &toolbar).unwrap();
        assert_eq!(point, [600.0, 18.0]);
        // Over a side panel that reaches the window's left edge: just to its right.
        let style = [[0.0, 130.0, 200.0, 700.0]];
        let point = nearest_uncovered([30.0, 400.0], [1200.0, 800.0], &style).unwrap();
        assert_eq!(point, [204.0, 400.0]);
    }

    #[test]
    fn a_point_between_panels_is_only_taken_where_it_is_uncovered() {
        // Two panels with a gap between them: the gap is uncovered, so a point over one edge
        // moves into the gap rather than onto the other panel.
        let panels = [[0.0, 0.0, 100.0, 100.0], [110.0, 0.0, 200.0, 100.0]];
        let point = nearest_uncovered([95.0, 50.0], [400.0, 400.0], &panels).unwrap();
        assert!(
            (104.0..=106.0).contains(&point[0]) && point[1] == 50.0,
            "{point:?}"
        );
    }

    #[test]
    fn a_window_covered_everywhere_has_no_uncovered_point() {
        let all = [[0.0, 0.0, 300.0, 300.0]];
        assert_eq!(nearest_uncovered([10.0, 10.0], [300.0, 300.0], &all), None);
    }
}

#[cfg(test)]
mod paste_routing_tests {
    use super::*;
    use crate::app::tests::{rt_for, state};

    fn tiny_png() -> Vec<u8> {
        rune::ClipboardImage::from_rgba(2, 2, &[255, 0, 0, 255].repeat(4))
            .unwrap()
            .png()
            .to_vec()
    }

    #[test]
    fn svg_text_pastes_as_svg_picture_by_default_and_chooser_switches_to_shapes_and_back() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        let svg = r#"<svg width="40" height="40" xmlns="http://www.w3.org/2000/svg"><rect x="2" y="2" width="36" height="36" fill="red"/></svg>"#;
        rt.paste_content(ClipboardContent::new(svg));
        rt.frame(0.02);

        assert_eq!(rt.state.store.document.elements.len(), 1);
        let el = &rt.state.store.document.elements[0];
        assert_eq!(el.kind, "image");
        assert!(
            el.image.as_ref().unwrap().asset.ends_with(".svg"),
            "expected .svg asset, got {:?}",
            el.image
        );
        let choice = rt.state.live_paste_choice().expect("chooser opens");
        assert_eq!(choice.chosen, Format::Picture);
        assert_eq!(choice.shapes, Some(Format::Svg));
        assert!(choice.offers_picture());

        rt.state.choose_paste(Format::Svg);
        assert_eq!(rt.state.live_paste_choice().unwrap().chosen, Format::Svg);
        assert!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .all(|e| e.kind != "image")
        );

        rt.state.choose_paste(Format::Picture);
        assert_eq!(
            rt.state.live_paste_choice().unwrap().chosen,
            Format::Picture
        );
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "image");
    }

    #[test]
    fn data_image_uri_pastes_as_picture_and_svg_data_uri_offers_shapes() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        let uri = "data:image/svg+xml;utf8,<svg width=\"40\" height=\"40\" xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"20\" height=\"20\"/></svg>";
        rt.paste_content(ClipboardContent::new(uri));
        rt.frame(0.02);

        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "image");
        let choice = rt.state.live_paste_choice().expect("chooser opens");
        assert_eq!(choice.chosen, Format::Picture);
        assert_eq!(choice.shapes, Some(Format::Svg));

        let mut rt2 = rt_for(state());
        rt2.pointer_move(400.0, 300.0);
        rt2.frame(0.0);
        let png_uri = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(tiny_png())
        );
        rt2.paste_content(ClipboardContent::new(png_uri));
        rt2.frame(0.02);
        assert_eq!(rt2.state.store.document.elements.len(), 1);
        assert_eq!(rt2.state.store.document.elements[0].kind, "image");
        let choice2 = rt2.state.live_paste_choice().expect("chooser opens");
        assert_eq!(choice2.chosen, Format::Picture);
        assert_eq!(choice2.shapes, None);
    }

    #[test]
    fn svg_mime_on_clipboard_beats_raster_preview_and_places_svg_picture() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        let preview = rune::ClipboardImage::from_rgba(2, 2, &[0, 0, 255, 255].repeat(4)).unwrap();
        let svg = b"<svg width=\"30\" height=\"30\" xmlns=\"http://www.w3.org/2000/svg\"><circle cx=\"15\" cy=\"15\" r=\"10\"/></svg>";
        let content = ClipboardContent::new("")
            .with_image(preview)
            .with_type("image/svg+xml", svg.to_vec());
        rt.paste_content(content);
        rt.frame(0.02);

        assert_eq!(rt.state.store.document.elements.len(), 1);
        let el = &rt.state.store.document.elements[0];
        assert_eq!(el.kind, "image");
        assert!(el.image.as_ref().unwrap().asset.ends_with(".svg"));
    }

    #[test]
    fn html_single_data_image_pastes_as_picture() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(tiny_png());
        let html = format!("<p><img src=\"data:image/png;base64,{png_b64}\"></p>");
        rt.paste_content(ClipboardContent::new("").with_html(html));
        rt.frame(0.02);

        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "image");
    }

    #[test]
    fn html_doc_pastes_readable_html_and_reports_empty_html() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        rt.paste_content(ClipboardContent::new("").with_html("<p>Hello from HTML</p>"));
        rt.frame(0.02);
        assert!(!rt.state.store.document.elements.is_empty());
        assert_eq!(rt.state.error, None);

        let mut rt2 = rt_for(state());
        rt2.pointer_move(400.0, 300.0);
        rt2.frame(0.0);
        rt2.paste_content(ClipboardContent::new("").with_html("<div></div>"));
        rt2.frame(0.02);
        assert!(rt2.state.store.document.elements.is_empty());
        assert_eq!(
            rt2.state.error.as_deref(),
            Some("The clipboard holds nothing this drawing can read")
        );
    }

    #[test]
    fn drawio_clipboard_xml_pastes_single_page_as_one_undo_step() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        let drawio = r#"<mxfile><diagram id="d1" name="Page-1"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="2" value="Box" style="rounded=1;" vertex="1" parent="1"><mxGeometry x="10" y="10" width="80" height="40" as="geometry"/></mxCell></root></mxGraphModel></diagram></mxfile>"#;
        rt.paste_content(ClipboardContent::new(drawio));
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.error, None);
    }

    #[test]
    fn crtalo_document_json_with_embedded_assets_stages_assets() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        let png = tiny_png();
        let name = crate::assets::name_for(&png, "png");
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let doc_json = format!(
            r#"{{"version":2,"meta":{{"title":"Clip"}},"embed_assets":true,"elements":[{{"id":"pic1","kind":"image","x":0,"y":0,"w":20,"h":20,"image":{{"asset":"{name}","natural":[2,2]}}}}],"embedded_assets":{{"{name}":"{b64}"}}}}"#
        );
        rt.paste_content(ClipboardContent::new(doc_json));
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert!(rt.state.assets.load(&name).is_ok());
    }

    #[test]
    fn paste_as_picture_supports_svg_text_and_table_supports_json_array() {
        let mut rt = rt_for(state());
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        rt.state.paste_intent = crate::app::PasteIntent::As(PasteAsTarget::Picture);
        let svg = r#"<svg width="24" height="24" xmlns="http://www.w3.org/2000/svg"><rect width="20" height="20"/></svg>"#;
        rt.paste_content(ClipboardContent::new(svg));
        rt.frame(0.02);
        assert_eq!(rt.state.store.document.elements.len(), 1);
        assert_eq!(rt.state.store.document.elements[0].kind, "image");

        let mut rt2 = rt_for(state());
        rt2.pointer_move(400.0, 300.0);
        rt2.frame(0.0);
        rt2.state.paste_intent = crate::app::PasteIntent::As(PasteAsTarget::Table);
        let json_table = r#"[{"name":"Alice","score":10},{"name":"Bob","score":20}]"#;
        rt2.paste_content(ClipboardContent::new(json_table));
        rt2.frame(0.02);
        assert_eq!(rt2.state.store.document.elements.len(), 1);
        assert_eq!(rt2.state.store.document.elements[0].kind, "table");
    }

    #[test]
    fn pasting_drawio_or_excalidraw_on_dark_paper_adapts_dark_ink() {
        // draw.io (goes through stage_ext_unit)
        let mut s = state();
        s.dark.set(true);
        s.store.document.meta.paper = Some("#111111".into());
        let mut rt = rt_for(s);
        rt.pointer_move(400.0, 300.0);
        rt.frame(0.0);
        let drawio = r#"<mxfile><diagram id="d1" name="Page 1"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="2" value="Hello" style="rounded=0;strokeColor=#111111;fontColor=#111111;fillColor=none;" vertex="1" parent="1"><mxGeometry x="0" y="0" width="120" height="60" as="geometry"/></mxCell></root></mxGraphModel></diagram></mxfile>"#;
        rt.paste_content(ClipboardContent::new(drawio));
        rt.frame(0.02);
        assert!(!rt.state.store.document.elements.is_empty());
        let rect = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "rect")
            .expect("draw.io rect");
        assert_ne!(
            rect.style.stroke, "#111111",
            "draw.io dark stroke should adapt on dark paper: {rect:?}"
        );

        // Excalidraw (goes through paste_text Excalidraw branch)
        let mut s2 = state();
        s2.dark.set(true);
        s2.store.document.meta.paper = Some("#111111".into());
        let mut rt2 = rt_for(s2);
        rt2.pointer_move(400.0, 300.0);
        rt2.frame(0.0);
        let excalidraw = r##"{"type":"excalidraw","version":2,"elements":[{"id":"r1","type":"rectangle","x":0,"y":0,"width":100,"height":60,"strokeColor":"#111111","backgroundColor":"transparent","fillStyle":"hachure","strokeWidth":1,"roughness":1,"opacity":100}]}"##;
        rt2.paste_content(ClipboardContent::new(excalidraw));
        rt2.frame(0.02);
        let rect2 = rt2
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "rect")
            .expect("excalidraw rect");
        assert_ne!(
            rect2.style.stroke, "#111111",
            "excalidraw dark stroke should adapt on dark paper: {rect2:?}"
        );
    }
}
