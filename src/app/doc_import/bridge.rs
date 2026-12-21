//! The narrow bridge between the Smart Import window and its backend.
//!
//! The window never parses a document. It asks an [`ImportBackend`] to probe a file, to convert one
//! unit at a time, and to redraw one unit with AI. What comes back is plain data: a manifest of units,
//! and for each converted unit the native [`Element`]s to append (scenes are ordinary elements of kind
//! `"scene"`) plus the staged assets those elements need. The backend never receives the `AppState`,
//! the Store, a transaction or a service handle, and it never writes the drawing: only the publish step
//! in `publish.rs` changes the document, with one commit.
//!
//! The desktop app installs [`super::backend::RealBackend`] on `AppState::new`. Bare
//! `DocImport::new` defaults to [`NoBackend`], which refuses every request with a stated reason so
//! tests or builds without a backend never pretend to import. Tests inject a fake backend.
#![allow(dead_code)] // Tests and alternative hosts implement or exercise only part of the contract.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::scene::Element;

/// A cancellation flag shared between the window and one worker. Setting it asks the worker to stop
/// at its next checkpoint; the window also ignores whatever the worker still reports.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// The shared flag, so a child process runner can watch for cancellation.
    pub(crate) fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

/// The kinds of document the bridge can read. Persisted nowhere, so the order is free to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceFormat {
    Pptx,
    Pdf,
    Xlsx,
    Drawio,
    Vsdx,
    Docx,
    Odp,
    Ods,
    Excalidraw,
    Html,
    Json,
    Ipynb,
    Marp,
}

impl SourceFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pptx => "PowerPoint",
            Self::Pdf => "PDF",
            Self::Xlsx => "Excel",
            Self::Drawio => "draw.io",
            Self::Vsdx => "Visio",
            Self::Docx => "Word",
            Self::Odp => "OpenDocument presentation",
            Self::Ods => "OpenDocument spreadsheet",
            Self::Excalidraw => "Excalidraw",
            Self::Html => "HTML",
            Self::Json => "JSON",
            Self::Ipynb => "Jupyter notebook",
            Self::Marp => "Marp slides",
        }
    }

    /// Formats whose units are sections rather than slide/page scenes by default.
    pub fn sections_by_default(self) -> bool {
        matches!(
            self,
            Self::Xlsx | Self::Docx | Self::Ods | Self::Html | Self::Json | Self::Ipynb
        )
    }
}

/// What one unit of the document is called in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
    Slide,
    Page,
    Sheet,
}

impl UnitKind {
    /// The word for one unit, lowercase, as it reads in a sentence.
    pub fn noun(self) -> &'static str {
        match self {
            Self::Slide => "slide",
            Self::Page => "page",
            Self::Sheet => "sheet",
        }
    }
}

/// One unit of the source as the probe found it. `key` is opaque to the window; `ordinal` is the
/// permanent 1-based position in the source and is what people see and type into the range field.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitInfo {
    pub key: String,
    pub ordinal: u32,
    pub kind: UnitKind,
    pub label: String,
    pub hidden: bool,
    /// Page or slide size in points; `None` when the source has no fixed size.
    pub size_pt: Option<[f32; 2]>,
    /// Source objects the unit holds, for the counts shown in the list.
    pub objects: u32,
}

/// How serious an issue is. `Block` stops Apply for the unit it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warn,
    Block,
}

/// A stable code with a user-facing detail. The window shows `detail`; it never shows source content
/// beyond what the backend chose to put there.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub code: String,
    pub severity: Severity,
    pub unit: Option<String>,
    pub count: u32,
    pub detail: String,
}

/// An opaque handle the backend issues for one snapshot of the chosen file. The window only passes it
/// back; it is released with [`ImportBackend::discard`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceToken(pub u64);

/// The result of probing a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub source: SourceToken,
    pub name: String,
    pub format: SourceFormat,
    pub bytes: u64,
    pub units: Vec<UnitInfo>,
    pub issues: Vec<Issue>,
}

/// How one unit is converted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The deterministic local conversion. Always the base for the unit.
    Automatic,
    /// An isolated AI redraw of the automatic result, reviewed before it can replace it.
    Redraw,
}

/// Whether the AI may rewrite the words on a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentChoice {
    Preserve,
    Simplify,
    Rewrite,
}

/// How much the AI may move things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutChoice {
    Preserve,
    Improve,
    Redesign,
}

/// Whether the AI reuses the source pictures or redraws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageChoice {
    Reuse,
    Redraw,
}

/// The visual style the AI aims for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleChoice {
    Original,
    Clean,
    Hand,
    /// A saved style, by its slug.
    Saved(String),
}

/// The AI redraw controls, frozen when a run starts. Changing them later affects only the next run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedrawOptions {
    /// The configured agent's display name and model id; the window shows both before a run.
    pub agent: String,
    pub model: String,
    pub style: StyleChoice,
    pub content: ContentChoice,
    pub layout: LayoutChoice,
    pub images: ImageChoice,
    /// Free text from the person, bounded to [`MAX_INSTRUCTIONS`] characters.
    pub instructions: String,
}

/// The longest instruction text a redraw accepts, in characters.
pub const MAX_INSTRUCTIONS: usize = 8_000;

/// An image the publish step must install before the elements that use it. `name` is the
/// content-addressed name the elements refer to; `path` is a private stage file the backend wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct StagedAsset {
    pub name: String,
    pub path: PathBuf,
}

/// An independently rendered original of one unit, staged privately beside its source's assets.
/// Only a real render of the source unit is called an original; a failure is reported as a
/// [`Fault`], never filled in with the converted result.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderedReference {
    /// The staged PNG, content-addressed in the source's private stage.
    pub asset: StagedAsset,
    /// Pixel size of the rendered PNG.
    pub pixels: [u32; 2],
    /// The renderer that produced it, for example `poppler pdftocairo 26.11.0`.
    pub renderer: String,
}

/// What one unit converts to: elements in append order, the assets they need, and the issues found.
#[derive(Clone, Debug, PartialEq)]
pub struct Additions {
    pub unit: String,
    pub elements: Vec<Element>,
    pub assets: Vec<StagedAsset>,
    pub issues: Vec<Issue>,
}

/// Why a backend request did not produce a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// This build cannot do the request; the message says why, and is shown as it is.
    Unavailable(String),
    /// The worker stopped because it was cancelled.
    Cancelled,
    /// The request failed for a reason the person can act on.
    Failed(String),
}

pub use crate::doc_import::formats::PdfMode;

/// The conversion choices that change what a unit's elements are. Layout choices (grid, columns)
/// never reach the backend: placing units is the publish step's job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConvertOptions {
    /// One explicit scene per unit. Off for workbooks, which keep their sections.
    pub scenes: bool,
    /// Speaker notes go into the scene settings. Never into visible elements.
    pub notes: bool,
    /// PDF conversion mode: editable native objects or flattened page images.
    pub pdf_mode: PdfMode,
}

/// The only things the window asks of a backend.
pub trait ImportBackend: Send + Sync {
    /// Whether this backend can import at all. A menu entry or palette action uses it to explain itself.
    fn available(&self) -> bool {
        true
    }

    /// Whether AI redraw can run here. Off unless the backend and an agent are both ready.
    fn redraw_available(&self) -> bool {
        false
    }

    /// Snapshots the file at `path` and lists its units. `path` is the file the person chose; the
    /// backend copies what it reads and never follows it again after the snapshot.
    fn probe(&self, path: &Path, cancel: &Cancel) -> Result<Probe, Fault>;

    /// Snapshots in-memory `bytes` under `name` and `format` and lists its units.
    fn probe_bytes(
        &self,
        _name: &str,
        _format: SourceFormat,
        _bytes: Vec<u8>,
        _cancel: &Cancel,
    ) -> Result<Probe, Fault> {
        Err(Fault::Unavailable(UNAVAILABLE_REASON.into()))
    }

    /// Converts one unit automatically, or redraws it with AI when `mode` is [`Mode::Redraw`] and the
    /// options are given. A redraw never changes the automatic result it was based on.
    fn convert(
        &self,
        source: SourceToken,
        unit: &str,
        mode: Mode,
        options: ConvertOptions,
        redraw: Option<&RedrawOptions>,
        cancel: &Cancel,
    ) -> Result<Additions, Fault>;

    /// Renders one unit independently of the conversion, for the review's Original pane. A
    /// backend without a safe local renderer for the source format returns `Fault::Unavailable`
    /// with the reason, so the review shows an honest fallback instead of a substitute picture.
    fn reference(
        &self,
        _source: SourceToken,
        _unit: &str,
        _cancel: &Cancel,
    ) -> Result<RenderedReference, Fault> {
        Err(Fault::Unavailable(
            "Original not rendered: no safe local reference renderer for this format in this build"
                .into(),
        ))
    }

    /// Releases a snapshot the window no longer needs. Called once when the window closes.
    fn discard(&self, _source: SourceToken) {}

    /// Updates the AI configuration the backend should use for later redraws. Test backends and
    /// refusers ignore it; the real bridge refreshes its live agent client.
    fn refresh_ai(&self, _settings: crate::ai::Settings, _client: Option<crate::ai::Client>) {}
}

/// A refusing backend for tests or builds without a reader: every request is refused with the
/// reason below.
#[derive(Debug, Default)]
pub struct NoBackend;

/// The reason shown wherever import is offered but cannot run in this build.
pub const UNAVAILABLE_REASON: &str = "Document import is not available in this build yet";

impl ImportBackend for NoBackend {
    fn available(&self) -> bool {
        false
    }

    fn probe(&self, _path: &Path, _cancel: &Cancel) -> Result<Probe, Fault> {
        Err(Fault::Unavailable(UNAVAILABLE_REASON.into()))
    }

    fn convert(
        &self,
        _source: SourceToken,
        _unit: &str,
        _mode: Mode,
        _options: ConvertOptions,
        _redraw: Option<&RedrawOptions>,
        _cancel: &Cancel,
    ) -> Result<Additions, Fault> {
        Err(Fault::Unavailable(UNAVAILABLE_REASON.into()))
    }
}

/// The backend tests and bare `DocImport::new` use: refusing. The app (`AppState::new`) installs
/// [`super::backend::RealBackend`] when its format service is available; a window constructed
/// without an explicit backend never promises an import this build cannot carry out.
pub fn default_backend() -> Arc<dyn ImportBackend> {
    Arc::new(NoBackend)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_backend_is_unavailable_and_refuses_probe_and_convert() {
        let backend = NoBackend;
        assert!(!backend.available());
        assert!(!backend.redraw_available());
        let cancel = Cancel::new();
        assert_eq!(
            backend.probe(Path::new("/tmp/deck.pptx"), &cancel),
            Err(Fault::Unavailable(UNAVAILABLE_REASON.into()))
        );
        assert_eq!(
            backend.convert(
                SourceToken(1),
                "s1",
                Mode::Automatic,
                ConvertOptions {
                    scenes: true,
                    notes: true,
                    pdf_mode: PdfMode::Editable,
                },
                None,
                &cancel,
            ),
            Err(Fault::Unavailable(UNAVAILABLE_REASON.into()))
        );
    }

    #[test]
    fn the_default_backend_is_the_refusing_one() {
        let backend = default_backend();
        assert!(!backend.available());
        assert_eq!(
            backend.probe(Path::new("/tmp/deck.pptx"), &Cancel::new()),
            Err(Fault::Unavailable(UNAVAILABLE_REASON.into()))
        );
    }
}
