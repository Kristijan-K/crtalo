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
    /// An offered SVG MIME type on the clipboard (beats raster preview images).
    SvgMime,
    /// A picture (screenshot, offered raster MIME, or single HTML data-URI image).
    Picture,
    /// Picture and code files as paths.
    Files,
    /// Plain text, read as a diagram, table, note, code or text.
    Text,
    /// HTML-only clipboard without a single table or single data-URI image.
    HtmlDoc,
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
    /// Clipboard offers an SVG MIME type.
    pub svg_mime: bool,
    /// Clipboard offers a WebP or JPEG MIME type.
    pub raster_mime: bool,
    /// HTML-only clipboard with a single `data:image/...` `<img>` and no substantial prose.
    pub html_picture: bool,
    /// HTML-only clipboard without a single table or single data-URI image.
    pub html_doc: bool,
    pub image: bool,
    pub files: bool,
    /// Plain text with something other than whitespace.
    pub text: bool,
    /// Any form has content. False means the clipboard is genuinely empty.
    pub present: bool,
}

/// The route for a set of forms. Precedence: native, then an empty clipboard, then documents,
/// then structured HTML, then SVG MIME, then pictures, files, text, HTML doc. A preview bitmap
/// never beats a document or an offered SVG, and a structured table beats the picture that often
/// comes with it.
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
    } else if forms.svg_mime {
        Route::SvgMime
    } else if forms.image || forms.raster_mime || forms.html_picture {
        Route::Picture
    } else if forms.files {
        Route::Files
    } else if forms.text {
        Route::Text
    } else if forms.html_doc {
        Route::HtmlDoc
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

const SVG_MIMES: [&str; 3] = [
    "image/svg+xml",
    "public.svg-image",
    "Scalable Vector Graphics",
];

const RASTER_MIMES: [&str; 4] = ["image/webp", "public.webp", "image/jpeg", "public.jpeg"];

fn find_offered_mime(content: &ClipboardContent, targets: &[&str]) -> Option<String> {
    content
        .offered_types()
        .iter()
        .map(String::as_str)
        .chain(content.custom_types().map(|(mime, _)| mime))
        .find(|mime| targets.iter().any(|target| mime.eq_ignore_ascii_case(target)))
        .map(str::to_owned)
}

/// Returns the first offered or custom SVG MIME type name on the clipboard, if any.
pub fn offered_svg_mime(content: &ClipboardContent) -> Option<String> {
    find_offered_mime(content, &SVG_MIMES)
}

/// Returns the first offered or custom WebP/JPEG MIME type name on the clipboard, if any.
pub fn offered_raster_mime(content: &ClipboardContent) -> Option<String> {
    find_offered_mime(content, &RASTER_MIMES)
}

/// If sanitized HTML contains a single `data:image/...` URI in an `<img src="...">` and no
/// substantial prose text, decodes and returns it via `import::decode_data_image_uri`.
pub fn extract_single_html_data_image(html: &str) -> Option<(&'static str, Vec<u8>)> {
    let clean = rune::clipboard::sanitize_html(html);
    let mut img_src: Option<String> = None;
    let mut img_count = 0usize;
    let mut prose = String::new();
    let mut rest = clean.as_str();

    while let Some(lt) = rest.find('<') {
        prose.push_str(&rest[..lt]);
        let after_lt = &rest[lt + 1..];
        let Some(tag_end) = find_tag_end(after_lt) else {
            break;
        };
        let tag = &after_lt[..tag_end];
        if is_img_tag(tag) {
            img_count += 1;
            if img_count > 1 {
                return None;
            }
            img_src = extract_src_attr(tag);
        }
        rest = &after_lt[tag_end + 1..];
    }
    prose.push_str(rest);

    if img_count != 1 || has_substantial_prose(&prose) {
        return None;
    }
    let src = img_src?;
    let unescaped = src.replace("&amp;", "&");
    import::decode_data_image_uri(unescaped.trim())
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in s.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
    }
    None
}

fn is_img_tag(tag: &str) -> bool {
    tag.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("img"))
        && tag
            .as_bytes()
            .get(3)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'/')
}

fn extract_src_attr(tag: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut i = 3;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &tag[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let v = &tag[v_start..i];
                if i < bytes.len() {
                    i += 1;
                }
                v
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                &tag[v_start..i]
            }
        } else {
            ""
        };
        if name.eq_ignore_ascii_case("src") {
            return Some(value.to_owned());
        }
    }
    None
}

fn has_substantial_prose(prose: &str) -> bool {
    let cleaned = prose
        .replace("&nbsp;", " ")
        .replace("&NBSP;", " ")
        .replace("&#160;", " ");
    cleaned
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}')
        .count()
        > 8
}

/// Whether a format is a structured reading: a table, chart, timeline, picture data URI or
/// diagram. These are not cut to the plain-text limit, because a truncated table or data URI is
/// silently wrong.
pub fn is_structured(format: Format) -> bool {
    matches!(
        format,
        Format::Table | Format::Chart(_) | Format::Timeline | Format::Picture
    ) || super::paste::is_diagram(format)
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
        let svg_mime = offered_svg_mime(content).is_some();
        let raster_mime = offered_raster_mime(content).is_some();
        // A validated table in the HTML wins over the plain text and the picture that often come
        // with it: the text is the TSV fallback, and the picture previews the same cells.
        let html_table = html.is_some_and(|h| super::office_clipboard::table_html(h).is_ok());
        let html_picture = !html_table
            && text.is_empty()
            && html.is_some_and(|h| extract_single_html_data_image(h).is_some());
        let html_doc = !html_table && text.is_empty() && html.is_some() && !html_picture;
        let present = !text.is_empty()
            || html.is_some()
            || image
            || svg_mime
            || raster_mime
            || !files.is_empty()
            || !content.web_files().is_empty()
            || content.rtf().is_some_and(|r| !r.trim().is_empty())
            || content.custom_types().next().is_some();
        Forms {
            native,
            window_copy,
            documents,
            html_table,
            svg_mime,
            raster_mime,
            html_picture,
            html_doc,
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
            && (import::is_json_object_array_table(text)
                || import::detect(text, None)
                    .iter()
                    .any(|c| c.format == Format::Table)))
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
    let html = content.html().map(str::trim).filter(|h| !h.is_empty());
    let has_text = !text.is_empty();
    let picture = content.image().is_some()
        || offered_svg_mime(content).is_some()
        || offered_raster_mime(content).is_some()
        || (has_text
            && (import::extract_svg(text).is_some()
                || import::decode_data_image_uri(text).is_some()))
        || html.is_some_and(|h| extract_single_html_data_image(h).is_some());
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

    #[test]
    fn offered_mime_helpers_match_svg_and_raster_case_insensitively() {
        let svg = ClipboardContent::new("").with_type("IMAGE/SVG+XML", b"<svg/>".to_vec());
        assert_eq!(offered_svg_mime(&svg).as_deref(), Some("IMAGE/SVG+XML"));
        assert_eq!(offered_raster_mime(&svg), None);

        let svg_mac = ClipboardContent::new("").with_type("public.svg-image", b"<svg/>".to_vec());
        assert_eq!(
            offered_svg_mime(&svg_mac).as_deref(),
            Some("public.svg-image")
        );

        let webp = ClipboardContent::new("").with_type("image/WEBP", b"RIFF".to_vec());
        assert_eq!(offered_raster_mime(&webp).as_deref(), Some("image/WEBP"));
        assert_eq!(offered_svg_mime(&webp), None);

        let png = ClipboardContent::new("").with_type("image/png", b"PNG".to_vec());
        assert_eq!(offered_svg_mime(&png), None);
        assert_eq!(offered_raster_mime(&png), None);
    }

    #[test]
    fn extract_single_html_data_image_accepts_bare_img_and_rejects_prose_or_multiples() {
        let png_uri = "data:image/png;base64,iVBORw0KGgo=";
        let html = format!("<html><body><!--StartFragment--><p>&nbsp;<img src=\"{png_uri}\" alt=\"icon\"></p><!--EndFragment--></body></html>");
        let (mime, bytes) = extract_single_html_data_image(&html).unwrap();
        assert_eq!(mime, "image/png");
        assert!(!bytes.is_empty());

        let two = format!("<img src=\"{png_uri}\"><img src=\"{png_uri}\">");
        assert_eq!(extract_single_html_data_image(&two), None);

        let prose = format!("<p>Here is a long caption beside the picture: <img src=\"{png_uri}\"></p>");
        assert_eq!(extract_single_html_data_image(&prose), None);

        let remote = "<img src=\"https://example.com/pic.png\">";
        assert_eq!(extract_single_html_data_image(remote), None);
    }

    #[test]
    fn svg_mime_beats_raster_picture_and_html_doc_precedes_unrecognized() {
        let svg_and_preview = Forms {
            svg_mime: true,
            image: true,
            ..forms()
        };
        assert_eq!(classify(&svg_and_preview), Route::SvgMime);

        let table_and_svg = Forms {
            html_table: true,
            svg_mime: true,
            ..forms()
        };
        assert_eq!(classify(&table_and_svg), Route::HtmlTable);

        let raster = Forms {
            raster_mime: true,
            ..forms()
        };
        assert_eq!(classify(&raster), Route::Picture);

        let html_pic = Forms {
            html_picture: true,
            ..forms()
        };
        assert_eq!(classify(&html_pic), Route::Picture);

        let html_doc = Forms {
            html_doc: true,
            ..forms()
        };
        assert_eq!(classify(&html_doc), Route::HtmlDoc);
    }

    #[test]
    fn is_structured_includes_picture_charts_timelines_and_diagrams() {
        assert!(is_structured(Format::Picture));
        assert!(is_structured(Format::Chart(None)));
        assert!(is_structured(Format::Timeline));
        assert!(is_structured(Format::Svg));
        assert!(is_structured(Format::Mermaid));
        assert!(is_structured(Format::Table));
        assert!(!is_structured(Format::Text));
        assert!(!is_structured(Format::Code));
    }

    #[test]
    fn paste_as_options_enables_picture_and_json_table() {
        let json_table =
            ClipboardContent::new(r#"[{"name":"Alice","score":10},{"name":"Bob","score":20}]"#);
        assert!(offers_table(&json_table));
        let opts = paste_as_options(&json_table);
        assert!(opts.iter().find(|o| o.target == PasteAsTarget::Table).unwrap().enabled);

        let svg_text = ClipboardContent::new("<svg width=\"20\" height=\"20\"><rect width=\"10\" height=\"10\"/></svg>");
        let opts = paste_as_options(&svg_text);
        assert!(opts.iter().find(|o| o.target == PasteAsTarget::Picture).unwrap().enabled);

        let data_uri = ClipboardContent::new("data:image/png;base64,iVBORw0KGgo=");
        let opts = paste_as_options(&data_uri);
        assert!(opts.iter().find(|o| o.target == PasteAsTarget::Picture).unwrap().enabled);

        let html_img = ClipboardContent::new("").with_html("<img src=\"data:image/png;base64,iVBORw0KGgo=\">");
        let opts = paste_as_options(&html_img);
        assert!(opts.iter().find(|o| o.target == PasteAsTarget::Picture).unwrap().enabled);
    }
}
