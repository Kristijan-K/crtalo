//! Pasting what is not our own clipboard format: text and HTML go through `import`.
use super::command::Tool;
use super::{AppState, Modal};
use crate::import::{self, Candidate, Format, Options};
use crate::scene::Hand;
use rune::ClipboardContent;

/// Longest plain text pasted at once; the importer has its own, larger, limit for structured text.
const MAX_PASTED_TEXT: usize = 20_000;

impl AppState {
    /// Paste text (and HTML when there is any) from another app at `at`, in world coordinates.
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
        let candidates = import::detect(&text, content.html());
        self.import_best(&text, &candidates, at);
    }

    /// Try each candidate in order; the first that imports wins. Plain text is the last resort,
    /// so a paste always lands somewhere.
    fn import_best(&mut self, text: &str, candidates: &[Candidate], at: [f32; 2]) -> Vec<String> {
        let options = Options {
            at,
            hand: Hand::Clean,
            dark: self.dark.get(),
        };
        for candidate in candidates {
            if let Ok(ids) = self.import_as(candidate.format, text, &options) {
                return ids;
            }
        }
        self.import_as(Format::Text, text, &options)
            .unwrap_or_default()
    }

    /// Import as one format, add the elements in one commit and select them.
    fn import_as(
        &mut self,
        format: Format,
        text: &str,
        options: &Options,
    ) -> Result<Vec<String>, String> {
        let imported = import::import(format, text, options)?;
        let ids: Vec<String> = imported.elements.iter().map(|e| e.id.clone()).collect();
        let mut next = self.store.document.clone();
        next.elements.extend(imported.elements);
        next.validate()
            .map_err(|e| format!("Imported content is invalid: {e}"))?;
        self.commit(next);
        self.selected = ids.clone();
        self.tool = Tool::Select;
        if !imported.warnings.is_empty() {
            self.status = imported.warnings.join(" ");
        }
        Ok(ids)
    }
}
