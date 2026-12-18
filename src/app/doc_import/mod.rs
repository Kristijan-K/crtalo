//! Smart Import in the window: File → Import document…, the command palette and (later) paste and drop
//! all begin here. The window is a modal (`Modal::DocImport`). Its state is `DocImport` in controller.rs;
//! its only contact with a document is `publish.rs`, which makes the one commit.
//!
//! The backend is reached only through `bridge::ImportBackend`. This build ships the refusing backend,
//! so the window says what is missing instead of pretending to import.
pub mod backend;
pub mod bridge;
pub mod controller;
pub mod events;
pub mod publish;

#[cfg(test)]
pub mod fake;
#[cfg(test)]
mod tests;

pub use controller::{DocImport, Phase, UnitStatus};

use std::path::PathBuf;

use super::{AppState, Modal};
use rune::{FileDialogOptions, Tx};

/// The file types the window offers in its picker. Real validation is the backend's job: this list only
/// narrows the dialog.
pub const PICKER_EXTENSIONS: [&str; 3] = ["pptx", "pdf", "xlsx"];

impl AppState {
    /// Installs the Smart Import backend. Integration calls this once with the real backend after
    /// constructing the window state; tests call it with a fake. The default stays [`bridge::NoBackend`].
    #[allow(dead_code)]
    pub fn set_doc_import_backend(&mut self, backend: std::sync::Arc<dyn bridge::ImportBackend>) {
        self.doc_import.backend = backend;
    }

    /// Opens the Import window on `path`. Refused while another dialog is open or work is running.
    pub(crate) fn doc_import_begin(&mut self, path: PathBuf) {
        self.start_doc_import(|doc_import, revision| doc_import.begin(path, revision));
    }

    /// Opens the Import window on in-memory `bytes`. Refused while another dialog is open or work is running.
    #[allow(dead_code)]
    pub(crate) fn doc_import_begin_bytes(
        &mut self,
        name: String,
        format: bridge::SourceFormat,
        bytes: Vec<u8>,
    ) {
        self.start_doc_import(|doc_import, revision| {
            doc_import.begin_bytes(name, format, bytes, revision)
        });
    }

    fn start_doc_import(&mut self, begin: impl FnOnce(&mut DocImport, u64) -> Result<(), String>) {
        if self.modal != Modal::None {
            self.error = Some("Close the current dialog first".into());
            return;
        }
        if self.doc_import.is_busy() {
            self.error = Some("An import is already working: cancel it first".into());
            return;
        }
        // The AI controls show the agent and model the next run would use; they are frozen per run.
        self.doc_import.redraw.agent = self.settings_agent.name().to_owned();
        self.doc_import.redraw.model = self
            .default_model
            .as_ref()
            .map(|m| m.id.clone())
            .unwrap_or_default();
        self.doc_import.redraw_open = false;
        match begin(&mut self.doc_import, self.store.revision) {
            Ok(()) => {
                self.popover = None;
                self.error = None;
                self.modal = Modal::DocImport;
                self.status = "Reading the document…".into();
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// File → Import document… and the palette: the desktop's file chooser, then the window.
    pub(crate) fn open_doc_import_picker(&mut self, tx: &mut Tx) {
        if !self.doc_import.backend.available() {
            self.error = Some(bridge::UNAVAILABLE_REASON.into());
            return;
        }
        if self.modal != Modal::None {
            self.error = Some("Close the current dialog first".into());
            return;
        }
        self.popover = None;
        tx.open_file(
            FileDialogOptions {
                title: "Import a document".into(),
                filters: vec![(
                    "Documents".into(),
                    PICKER_EXTENSIONS.iter().map(|e| (*e).to_owned()).collect(),
                )],
                ..Default::default()
            },
            |s: &mut AppState, result, _tx| match result {
                Ok(Some(path)) => s.doc_import_begin(path),
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    /// Closes the window and releases its source. Refused while the one commit is being made.
    pub(crate) fn close_doc_import(&mut self) {
        if self.doc_import.phase == Phase::Applying {
            return;
        }
        self.finish_doc_import();
    }

    /// Closes after the one commit has completed. The commit already owns the result, so the
    /// applying guard no longer refuses the close.
    pub(crate) fn close_doc_import_after_apply(&mut self) {
        self.finish_doc_import();
    }

    fn finish_doc_import(&mut self) {
        if let Some(source) = self.doc_import.cancel() {
            self.doc_import.backend.clone().discard(source);
        }
        if self.modal == Modal::DocImport {
            self.modal = Modal::None;
        }
    }

    /// Cancel: stops the work and leaves the drawing exactly as it was.
    pub(crate) fn cancel_doc_import(&mut self) {
        self.close_doc_import();
        self.status = "Import cancelled. The drawing is unchanged.".into();
    }

    /// Escape: a review goes back to the selection, anything else closes or cancels.
    pub(crate) fn doc_import_escape(&mut self) {
        match self.doc_import.phase {
            Phase::Review => self.doc_import.back(),
            Phase::Select | Phase::Failed | Phase::Probing | Phase::Converting => {
                self.cancel_doc_import()
            }
            Phase::Closed | Phase::Applying => {}
        }
    }

    /// A single document file pasted from the clipboard opens the Import window when a backend is
    /// available. Returns whether the paste was taken; without a backend the clipboard falls back
    /// to the named diagnostic in `paste_files`.
    pub(crate) fn route_pasted_document(&mut self, files: &[PathBuf]) -> bool {
        let Some(path) = super::paste_route::sole_document(files) else {
            return false;
        };
        if self.gesture.is_some()
            || self.modal != Modal::None
            || !self.doc_import.backend.available()
        {
            return false;
        }
        self.doc_import_begin(path.to_path_buf());
        true
    }

    /// A single dropped document of a supported kind opens the window; anything else is left to the
    /// drop handlers that already exist. Returns whether the drop was taken.
    pub(crate) fn route_dropped_document(&mut self, files: &[PathBuf]) -> bool {
        let [path] = files else {
            return false;
        };
        let supported = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| PICKER_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)));
        if !supported || self.modal != Modal::None || !self.doc_import.backend.available() {
            return false;
        }
        self.doc_import_begin(path.clone());
        true
    }

    /// Starts converting the selection, reporting a refusal in the window.
    pub(crate) fn doc_import_convert(&mut self) {
        if let Err(message) = self.doc_import.convert_selected() {
            self.doc_import.notice = Some(message);
        }
    }

    /// Enter: convert the selection, or apply the review when Apply is enabled. Returns whether it
    /// handled the key; a disabled action keeps the key and says why in the window.
    pub(crate) fn doc_import_primary(&mut self) -> bool {
        match self.doc_import.phase {
            Phase::Select => {
                // A typed range is applied first, so Enter means what the field says.
                if !self.doc_import.range.text.trim().is_empty()
                    && self.doc_import.apply_range().is_err()
                {
                    return true;
                }
                self.doc_import_convert();
                true
            }
            Phase::Review => {
                self.doc_import_apply();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn doc_import_retry(&mut self, key: &str) {
        if let Err(message) = self.doc_import.retry(key) {
            self.doc_import.notice = Some(message);
        }
    }

    pub(crate) fn doc_import_run_redraw(&mut self, key: &str) {
        if let Err(message) = self.doc_import.run_redraw(key) {
            self.doc_import.notice = Some(message);
        }
    }

    /// Replan: the review is planned again against the drawing as it is now.
    pub(crate) fn doc_import_replan(&mut self) {
        let revision = self.store.revision;
        self.doc_import.replan(revision);
    }

    /// Once per frame: applies the worker events that belong to the current run.
    pub(crate) fn poll_doc_import(&mut self) -> bool {
        self.doc_import.poll()
    }
}
