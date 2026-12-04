//! Pasting what is not our own clipboard format: text and HTML go through `import`, and the
//! chooser beside a paste offers the other readings of the same text.
use super::command::Tool;
use super::{AppState, Modal};
use crate::import::{self, Format, Imported, Options};
use crate::scene::Hand;
use rune::ClipboardContent;
use std::time::{Duration, Instant};

/// Longest plain text pasted at once; the importer has its own, larger, limit for structured text.
const MAX_PASTED_TEXT: usize = 20_000;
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
}
