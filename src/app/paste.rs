//! Pasting what is not our own clipboard format: text and HTML go through `import`, and the
//! chooser beside a paste offers the other readings of the same text.
use super::command::Tool;
use super::{AppState, Modal};
use crate::import::{self, Format, Imported, Options};
use crate::scene::{Author, Element, Hand, ImageData};
use rune::ClipboardContent;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Longest plain text pasted at once; the importer has its own, larger, limit for structured text.
const MAX_PASTED_TEXT: usize = 20_000;
/// Largest file read from a paste or a drop; pictures are checked again when stored.
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Largest source file pasted as a code card.
const MAX_CODE_BYTES: u64 = 500_000;
const PICTURE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "svg"];
const CODE_EXTENSIONS: [&str; 26] = [
    "rs", "py", "js", "jsx", "ts", "tsx", "go", "c", "h", "cc", "cpp", "hpp", "java", "kt", "cs",
    "swift", "rb", "php", "sh", "sql", "toml", "yaml", "yml", "json", "html", "css",
];
/// How long the chooser stays up after a paste.
pub const CHOOSER_LIFETIME: Duration = Duration::from_secs(8);

/// The last foreign paste and the other ways it could have been read.
#[derive(Clone, Debug)]
pub struct PasteChoice {
    /// The document revision the paste left behind. The chooser only applies while nothing has
    /// been edited since.
    pub revision: u64,
    pub text: String,
    /// Where the paste was centred, in world coordinates.
    pub at: [f32; 2],
    /// The diagram reading, when the paste is one: offered as "Shapes".
    pub shapes: Option<Format>,
    pub chosen: Format,
    pub shown: Instant,
}

impl PasteChoice {
    /// The rows of the chooser: label, the format it imports as, and whether it is current.
    pub fn alternatives(&self) -> Vec<(&'static str, Format)> {
        let mut rows = Vec::new();
        if let Some(shapes) = self.shapes {
            rows.push(("Shapes", shapes));
        }
        rows.push(("Code", Format::Code));
        rows.push(("Text", Format::Text));
        rows
    }

    /// The row that a format belongs to, so Prose and Url show as Text.
    pub fn row_of(format: Format) -> &'static str {
        match format {
            Format::Code => "Code",
            Format::Text | Format::Prose | Format::Url => "Text",
            _ => "Shapes",
        }
    }

    pub fn expired(&self) -> bool {
        self.shown.elapsed() >= CHOOSER_LIFETIME
    }
}

/// Diagram formats: they become shapes, arrows and frames rather than text or code.
pub fn is_diagram(format: Format) -> bool {
    matches!(
        format,
        Format::Mermaid
            | Format::Sql
            | Format::Table
            | Format::Compose
            | Format::Excalidraw
            | Format::Svg
            | Format::OpenApi
            | Format::OpenDraw
    )
}

impl AppState {
    fn import_options(&self, at: [f32; 2]) -> Options {
        Options {
            at,
            hand: Hand::Clean,
            dark: self.dark.get(),
        }
    }

    /// Paste text (and HTML when there is any) from another app, centred on `at`.
    pub fn paste_foreign(&mut self, content: &ClipboardContent, at: [f32; 2]) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Some(image) = content.image() {
            self.place_picture(image.png(), at);
            return;
        }
        if !content.files().is_empty() {
            self.paste_files(content.files(), at);
            return;
        }
        let text: String = content
            .text()
            .trim()
            .chars()
            .take(MAX_PASTED_TEXT)
            .collect();
        if text.is_empty() {
            return;
        }
        let options = self.import_options(at);
        let candidates = import::detect(&text, content.html());
        // The first candidate that imports wins; plain text is the last resort, so a paste
        // always lands somewhere.
        let mut reading = None;
        for candidate in &candidates {
            if let Ok(imported) = import::import(candidate.format, &text, &options) {
                reading = Some((candidate.format, imported));
                break;
            }
        }
        let (format, imported) = match reading {
            Some(found) => found,
            None => match import::import(Format::Text, &text, &options) {
                Ok(imported) => (Format::Text, imported),
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            },
        };
        let shapes = is_diagram(format).then_some(format);
        if self.add_imported(imported).is_empty() {
            return;
        }
        self.paste_choice = Some(PasteChoice {
            revision: self.store.revision,
            text,
            at,
            shapes,
            chosen: format,
            shown: Instant::now(),
        });
    }

    /// Commit imported elements as one step, and select them.
    fn add_imported(&mut self, imported: Imported) -> Vec<String> {
        let ids: Vec<String> = imported.elements.iter().map(|e| e.id.clone()).collect();
        let mut next = self.store.document.clone();
        next.elements.extend(imported.elements);
        if next.validate().is_err() {
            self.error = Some("Imported content is invalid".into());
            return Vec::new();
        }
        self.commit(next);
        self.selected = ids.clone();
        self.tool = Tool::Select;
        if !imported.warnings.is_empty() {
            self.status = imported.warnings.join(" ");
        }
        ids
    }

    /// The chooser picked another reading of the last paste. The paste's own step is undone and
    /// the new reading committed in its place, so one undo goes back to before the paste.
    pub fn choose_paste(&mut self, format: Format) {
        let Some(choice) = self.paste_choice.clone() else {
            return;
        };
        if self.store.revision != choice.revision || choice.chosen == format {
            return;
        }
        let options = self.import_options(choice.at);
        let imported = match import::import(format, &choice.text, &options) {
            Ok(imported) => imported,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        self.store.undo();
        self.selected.clear();
        if self.add_imported(imported).is_empty() {
            return;
        }
        self.paste_choice = Some(PasteChoice {
            revision: self.store.revision,
            chosen: format,
            ..choice
        });
    }

    /// Hide the chooser once its time is up. Returns whether anything changed.
    pub(super) fn expire_paste_choice(&mut self) -> bool {
        if self.paste_choice.as_ref().is_some_and(PasteChoice::expired) {
            self.paste_choice = None;
            return true;
        }
        false
    }

    /// Files dropped on the window, or pasted as files, land where the pointer is.
    pub fn paste_files(&mut self, files: &[PathBuf], at: [f32; 2]) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        for (index, path) in files.iter().enumerate() {
            // Several files fan out diagonally so none hides another.
            let spot = [at[0] + 40.0 * index as f32, at[1] + 40.0 * index as f32];
            let extension = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if PICTURE_EXTENSIONS.contains(&extension.as_str()) {
                match read_limited(path, MAX_FILE_BYTES) {
                    Ok(bytes) => {
                        self.place_picture(&bytes, spot);
                    }
                    Err(e) => self.status = format!("Cannot paste {name}: {e}"),
                }
            } else if CODE_EXTENSIONS.contains(&extension.as_str()) {
                let text = read_limited(path, MAX_CODE_BYTES).and_then(|bytes| {
                    String::from_utf8(bytes).map_err(|_| "not UTF-8 text".to_string())
                });
                let imported = text.and_then(|text| {
                    import::import(Format::Code, &text, &self.import_options(spot))
                });
                match imported {
                    Ok(imported) => {
                        self.add_imported(imported);
                    }
                    Err(e) => self.status = format!("Cannot paste {name}: {e}"),
                }
            } else {
                self.status = format!("Cannot paste {name}: not a picture or code file");
            }
        }
    }

    /// Store picture bytes and place them centred on `at`, no larger than 70% of the view.
    pub fn place_picture(&mut self, bytes: &[u8], at: [f32; 2]) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        let added = match self.assets.add_bytes(bytes) {
            Ok(added) => added,
            Err(e) => {
                self.status = format!("Cannot paste that picture: {e}");
                return false;
            }
        };
        let [natural_w, natural_h] = added.natural;
        let zoom = self.store.document.viewport.zoom.max(0.0001);
        let room = [
            self.canvas_size[0] / zoom * 0.7,
            self.canvas_size[1] / zoom * 0.7,
        ];
        let fit = (room[0] / natural_w).min(room[1] / natural_h).min(1.0);
        let mut e = Element::new("image", 0.0, 0.0);
        e.w = natural_w * fit;
        e.h = natural_h * fit;
        e.x = at[0] - e.w / 2.0;
        e.y = at[1] - e.h / 2.0;
        e.image = Some(ImageData {
            asset: added.name,
            natural: added.natural,
            ..ImageData::default()
        });
        e.style.fill = "transparent".into();
        e.author = Some(Author::Import);
        let id = e.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(e);
        if next.validate().is_err() {
            self.error = Some("That picture cannot be placed".into());
            return false;
        }
        self.commit(next);
        self.selected = vec![id];
        self.tool = Tool::Select;
        true
    }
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
