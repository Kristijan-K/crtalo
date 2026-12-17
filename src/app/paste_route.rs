//! Which form of a paste or drop is the document. Every form the clipboard offers is looked at
//! before any text limit applies, and the answer is one `Route`, so the caller dispatches once.
//! The classifier is pure: it reads a `Forms` value, so the precedence table is tested without a
//! clipboard. Document files are recognised here and routed to the Import window when a backend is
//! available; without one they get the named diagnostic, so the route never turns a document into
//! a fake picture or code card.
use crate::import::{self, Format};
use rune::ClipboardContent;
use std::path::{Path, PathBuf};

/// Document formats recognised for routing. Recognition only: no reader is enabled for them, and
/// a preview picture that comes with one never stands in for it.
pub const DOCUMENT_EXTENSIONS: [&str; 10] = [
    "pptx",
    "pdf",
    "docx",
    "xlsx",
    "odp",
    "ods",
    "vsdx",
    "ipynb",
    "drawio",
    "excalidraw",
];

/// Where a paste or drop goes. Variants are listed in precedence order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Nothing on the clipboard and nothing copied in this window.
    Nothing,
    /// Our own JSON payload. Handled before the foreign routes are reached.
    Native,
    /// The system clipboard is genuinely empty: this window's last copy may be pasted.
    WindowCopy,
    /// One or more document files. With an import backend installed the file opens the Import
    /// window; otherwise it gets a diagnostic. Any preview picture that came with it is ignored.
    Document,
    /// A structured HTML table, parsed from its sanitized fragment even when plain text or a
    /// picture comes beside it.
    HtmlTable,
    /// A picture (screenshot or image data).
    Picture,
    /// Picture and code files as paths.
    Files,
    /// Plain text, read as a diagram, table, note, code or text.
    Text,
    /// Something is on the clipboard but no route can read it. Reported, never silently dropped.
    Unrecognized,
}

/// The target of Edit → Paste as…. The menu that asks for one is the document UI's; the app
/// side only needs the target to read the clipboard the same way the other paths do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteAsTarget {
    Table,
    Picture,
    Text,
    Code,
}

/// What the clipboard offers, reduced to the facts the classifier decides on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Forms {
    /// A valid native Crtalo payload.
    pub native: bool,
    /// This window has copied something that can be pasted if the clipboard is empty.
    pub window_copy: bool,
    /// Some file on the clipboard has a document extension.
    pub documents: bool,
    /// Sanitized HTML with exactly one bounded table, whatever plain text or picture comes with it.
    pub html_table: bool,
    pub image: bool,
    pub files: bool,
    /// Plain text with something other than whitespace.
    pub text: bool,
    /// Any form has content. False means the clipboard is genuinely empty.
    pub present: bool,
}

/// The route for a set of forms. Precedence: native, then an empty clipboard, then documents,
/// then structured HTML, then pictures, files, text. A preview bitmap never beats a document, and
/// a structured table beats the picture that often comes with it.
pub fn classify(forms: &Forms) -> Route {
    if forms.native {
        return Route::Native;
    }
    if !forms.present {
        return if forms.window_copy {
            Route::WindowCopy
        } else {
            Route::Nothing
        };
    }
    if forms.documents {
        Route::Document
    } else if forms.html_table {
        Route::HtmlTable
    } else if forms.image {
        Route::Picture
    } else if forms.files {
        Route::Files
    } else if forms.text {
        Route::Text
    } else {
        Route::Unrecognized
    }
}

/// Whether a file is a document format Smart Import routes by extension.
pub fn is_document(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|e| DOCUMENT_EXTENSIONS.contains(&e.as_str()))
}

/// The single document file to open in the Import window: one file on the clipboard whose
/// extension is a known document format. Multiple files stay an ordinary file paste (the queue
/// is not part of the paste route yet), and a string that merely looks like a path is never read.
pub fn sole_document(files: &[PathBuf]) -> Option<&Path> {
    let [path] = files else {
        return None;
    };
    is_document(path).then_some(path.as_path())
}

/// Whether a format is a structured reading: a table, chart, timeline or diagram. These are not
/// cut to the plain-text limit, because a truncated table is a silently wrong table.
pub fn is_structured(format: Format) -> bool {
    matches!(format, Format::Table | Format::Chart(_) | Format::Timeline)
        || super::paste::is_diagram(format)
}

impl Forms {
    /// The forms of the system clipboard. `native` is decided by the caller, which owns the
    /// payload format; `window_copy` says whether this window has something to paste.
    pub fn of(content: &ClipboardContent, native: bool, window_copy: bool) -> Self {
        let text = content.text().trim();
        let html = content.html().map(str::trim).filter(|h| !h.is_empty());
        let files = content.files();
        let image = content.image().is_some();
        let documents = files.iter().any(|f| is_document(f));
        // A validated table in the HTML wins over the plain text and the picture that often come
        // with it: the text is the TSV fallback, and the picture previews the same cells.
        let html_table = html.is_some_and(|h| super::office_clipboard::table_html(h).is_ok());
        let present = !text.is_empty()
            || html.is_some()
            || image
            || !files.is_empty()
            || !content.web_files().is_empty()
            || content.rtf().is_some_and(|r| !r.trim().is_empty())
            || content.custom_types().next().is_some();
        Forms {
            native,
            window_copy,
            documents,
            html_table,
            image,
            files: !files.is_empty(),
            text: !text.is_empty(),
            present,
        }
    }
}

/// The Paste-as readings the clipboard really offers, from the same content facts. Used by the
/// Paste as menu to enable only what is present.
pub fn offers_table(content: &ClipboardContent) -> bool {
    let text = content.text().trim();
    let html = content.html().map(str::trim).filter(|h| !h.is_empty());
    html.is_some_and(|h| super::office_clipboard::table_html(h).is_ok())
        || (!text.is_empty()
            && import::detect(text, None)
                .iter()
                .any(|c| c.format == Format::Table))
}

/// One row of Edit → Paste as…. The enabled flag and reason come from the clipboard forms that
/// were actually present when the menu opened; the app carries no clipboard bytes in the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteAsOption {
    pub target: PasteAsTarget,
    pub label: &'static str,
    pub enabled: bool,
    /// Why the option is disabled; empty when it is enabled.
    pub reason: &'static str,
}

/// The Paste as menu, in its fixed order, drawn from the representations the clipboard actually
/// has. There are no rows for readings the app cannot carry out (rich text, charts, Office
/// package selections): a disabled row says what is missing and never guesses.
pub fn paste_as_options(content: &ClipboardContent) -> Vec<PasteAsOption> {
    let text = content.text().trim();
    let has_text = !text.is_empty();
    let picture = content.image().is_some();
    let row = |target, label, present, missing| PasteAsOption {
        target,
        label,
        enabled: present,
        reason: if present { "" } else { missing },
    };
    vec![
        row(
            PasteAsTarget::Table,
            "Table",
            offers_table(content),
            "No table on the clipboard",
        ),
        row(
            PasteAsTarget::Picture,
            "Picture",
            picture,
            "No picture on the clipboard",
        ),
        row(
            PasteAsTarget::Text,
            "Text",
            has_text,
            "No plain text on the clipboard",
        ),
        row(
            PasteAsTarget::Code,
            "Code",
            has_text,
            "No plain text on the clipboard",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forms() -> Forms {
        Forms {
            present: true,
            ..Forms::default()
        }
    }

    #[test]
    fn an_empty_clipboard_uses_the_window_copy_only_when_there_is_one() {
        assert_eq!(classify(&Forms::default()), Route::Nothing);
        let copy = Forms {
            window_copy: true,
            ..Forms::default()
        };
        assert_eq!(classify(&copy), Route::WindowCopy);
    }

    #[test]
    fn a_present_form_always_beats_the_window_copy() {
        let image = Forms {
            image: true,
            window_copy: true,
            ..forms()
        };
        assert_eq!(classify(&image), Route::Picture);
        let text = Forms {
            text: true,
            window_copy: true,
            ..forms()
        };
        assert_eq!(classify(&text), Route::Text);
    }

    #[test]
    fn native_wins_over_everything() {
        let all = Forms {
            native: true,
            documents: true,
            image: true,
            text: true,
            window_copy: true,
            ..forms()
        };
        assert_eq!(classify(&all), Route::Native);
    }

    #[test]
    fn a_document_beats_its_preview_picture() {
        let deck = Forms {
            documents: true,
            image: true,
            files: true,
            ..forms()
        };
        assert_eq!(classify(&deck), Route::Document);
    }

    #[test]
    fn a_structured_html_table_beats_the_picture_beside_it() {
        let office = Forms {
            html_table: true,
            image: true,
            ..forms()
        };
        assert_eq!(classify(&office), Route::HtmlTable);
    }

    #[test]
    fn picture_beats_files_and_files_beat_text() {
        let picture_file = Forms {
            image: true,
            files: true,
            text: true,
            ..forms()
        };
        assert_eq!(classify(&picture_file), Route::Picture);
        let files = Forms {
            files: true,
            text: true,
            ..forms()
        };
        assert_eq!(classify(&files), Route::Files);
    }

    #[test]
    fn content_no_route_reads_is_reported_not_dropped() {
        let html_prose = forms();
        assert_eq!(classify(&html_prose), Route::Unrecognized);
    }

    #[test]
    fn document_extensions_are_recognised_case_insensitively() {
        assert!(is_document(Path::new("Deck.PPTX")));
        assert!(is_document(Path::new("/a/b/report.pdf")));
        for ext in DOCUMENT_EXTENSIONS {
            assert!(is_document(Path::new(&format!("sample.{ext}"))), "{ext}");
            assert!(
                is_document(Path::new(&format!("SAMPLE.{}", ext.to_ascii_uppercase()))),
                "{ext}"
            );
        }
        assert!(!is_document(Path::new("shot.png")));
        assert!(!is_document(Path::new("notes.md")));
        assert!(!is_document(Path::new("pptx")));
    }

    #[test]
    fn sole_document_requires_one_known_document_file() {
        let deck = PathBuf::from("/a/deck.pptx");
        assert_eq!(
            sole_document(std::slice::from_ref(&deck)),
            Some(deck.as_path())
        );
        assert_eq!(
            sole_document(&[deck.clone(), PathBuf::from("/a/more.pdf")]),
            None
        );
        assert_eq!(sole_document(&[PathBuf::from("/a/shot.png")]), None);
        assert_eq!(sole_document(&[]), None);
    }
}
