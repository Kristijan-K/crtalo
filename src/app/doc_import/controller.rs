//! The Smart Import window's state, and the workers that talk to the backend.
//!
//! Work runs on a plain thread per run. A worker holds only its own inputs (a source token, unit keys,
//! option values and a cancel flag), never window state, and reports back through [`Emitter`]. The
//! window applies an event only when it belongs to the current job and generation, carries the current
//! attempt for its unit, and is newer than the last accepted event (see `events.rs`). So a cancelled,
//! replanned or retried run can finish late without changing anything.
//!
//! Phases: `Closed → Probing → Select → Converting → Review → Applying`, then closed, with `Failed` for a
//! probe that could not read the file. Review can go back to Select, which keeps the conversions that
//! are still valid. Only `Review` can be applied; `publish.rs` owns that one commit.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use rune::TextEdit;

use super::bridge::{
    Additions, Cancel, ContentChoice, ConvertOptions, Fault, ImageChoice, ImportBackend,
    LayoutChoice, Mode, PdfMode, Probe, RedrawOptions, RenderedReference, Severity, SourceFormat,
    SourceToken, StyleChoice, UNAVAILABLE_REASON, UnitInfo, default_backend,
};
use super::events::{Event, JobId, Kind};
use crate::ai::{self, SharedWake};

/// Where the window is in the import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Closed,
    /// Reading the file and listing its units.
    Probing,
    /// Choosing units, mode and options.
    Select,
    /// Converting the selected units; progress is shown per unit.
    Converting,
    /// The results, side by side with the source, and the issues.
    Review,
    /// The one commit is being made. Nothing else can start meanwhile.
    Applying,
    /// The probe could not read the file. The window shows why and can only close.
    Failed,
}

/// How one unit stands in this import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnitStatus {
    /// Selected and queued or running.
    Working,
    /// Automatic conversion is ready.
    Ready,
    /// An AI redraw is ready and will be used when the unit's mode is Redraw.
    Redrawn,
    /// The automatic conversion failed; retry or exclude the unit.
    Failed(String),
    /// The AI redraw failed; the automatic version is still there and is what gets imported.
    RedrawFailed(String),
    /// Taken out of this import.
    Excluded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    /// Rows of `columns` units, in source order.
    Grid,
    /// One column, top to bottom.
    Vertical,
}

/// Choices that shape the result. Scene and notes choices change conversion, so they invalidate it;
/// arrangement only moves finished units and never reruns anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanOptions {
    pub scenes: bool,
    pub notes: bool,
    pub pdf_mode: PdfMode,
    pub arrange: Arrange,
    /// Grid columns; `None` uses the default, min(4, units).
    pub columns: Option<u32>,
}

impl PlanOptions {
    /// The defaults for a format: explicit scenes except for workbooks, which keep their sections.
    pub fn for_format(format: SourceFormat) -> Self {
        Self {
            scenes: !format.sections_by_default(),
            notes: true,
            pdf_mode: PdfMode::Editable,
            arrange: Arrange::Grid,
            columns: None,
        }
    }

    /// The columns a grid of `units` units uses.
    pub fn grid_columns(&self, units: usize) -> u32 {
        self.columns
            .unwrap_or(4.min(units.max(1) as u32))
            .clamp(1, units.max(1) as u32)
    }

    fn convert(&self) -> ConvertOptions {
        ConvertOptions {
            scenes: self.scenes,
            notes: self.notes,
            pdf_mode: self.pdf_mode,
        }
    }
}

/// The whole import window. Lives in `AppState`; holds no drawing data of its own.
pub struct DocImport {
    /// The backend this window asks. [`default_backend`] refuses everything until integration.
    pub backend: Arc<dyn ImportBackend>,
    waker: SharedWake,
    pub phase: Phase,
    /// The file the person chose.
    pub path: Option<PathBuf>,
    pub probe: Option<Probe>,
    /// The job whose events are accepted, and its generation.
    pub job: Option<JobId>,
    pub generation: u64,
    /// Sequence numbers are global to the window, so a late worker can never overtake a newer one.
    seq: Arc<AtomicU64>,
    last_seq: u64,
    worker: Option<JoinHandle<()>>,
    cancel: Option<Cancel>,
    rx: Option<Receiver<Event>>,
    /// Per unit key: selected for this import. Parallel to `probe.units`.
    pub selected: Vec<bool>,
    /// Whether hidden units are listed. Listing does not select them.
    pub show_hidden: bool,
    pub range: TextEdit,
    pub range_error: Option<String>,
    /// The AI instructions as typed. Copied into `redraw.instructions` when a redraw runs.
    pub instructions: TextEdit,
    /// A line for the person: why something is blocked or what just happened.
    pub notice: Option<String>,
    pub options: PlanOptions,
    /// Per unit key: automatic or AI redraw. Automatic when absent.
    pub modes: BTreeMap<String, Mode>,
    pub statuses: BTreeMap<String, UnitStatus>,
    /// Automatic results. Kept even when a redraw is chosen, so the fallback is always there.
    pub automatic: BTreeMap<String, Additions>,
    pub redrawn: BTreeMap<String, Additions>,
    /// Per unit key: an independent original render, or the honest reason it was not rendered.
    pub references: BTreeMap<String, Result<RenderedReference, String>>,
    /// The AI redraw style choices shown in the review: Default and the person's styles.
    pub styles: Vec<crate::styles::StyleInfo>,
    /// Attempts per unit key, so a retry's results are told apart from older ones.
    pub attempts: BTreeMap<String, u32>,
    /// The unit the review shows.
    pub focus: Option<String>,
    /// The AI redraw controls. Frozen per run when the run starts.
    pub redraw: RedrawOptions,
    pub redraw_open: bool,
    pub compare_zoom: f32,
    /// The drawing revision the review was planned against. Apply needs it to still be current.
    pub base_revision: Option<u64>,
    /// The first unit shown in the select list; the list is paged so long decks stay light.
    pub list_page: usize,
}

/// Units shown per page in the select list.
pub const LIST_PAGE: usize = 100;

impl DocImport {
    pub fn new(waker: SharedWake) -> Self {
        Self::with_backend(waker, default_backend())
    }

    /// Builds the window with the backend it will ask. Integration installs the real backend here;
    /// tests use the fake. The default [`DocImport::new`] keeps [`super::bridge::NoBackend`].
    pub fn with_backend(waker: SharedWake, backend: Arc<dyn ImportBackend>) -> Self {
        Self {
            backend,
            waker,
            phase: Phase::Closed,
            path: None,
            probe: None,
            job: None,
            generation: 0,
            seq: Arc::new(AtomicU64::new(0)),
            last_seq: 0,
            worker: None,
            cancel: None,
            rx: None,
            selected: Vec::new(),
            show_hidden: false,
            range: TextEdit::new(""),
            range_error: None,
            instructions: TextEdit::new(""),
            notice: None,
            options: PlanOptions {
                scenes: true,
                notes: true,
                pdf_mode: PdfMode::Editable,
                arrange: Arrange::Grid,
                columns: None,
            },
            modes: BTreeMap::new(),
            statuses: BTreeMap::new(),
            automatic: BTreeMap::new(),
            redrawn: BTreeMap::new(),
            references: BTreeMap::new(),
            styles: Vec::new(),
            attempts: BTreeMap::new(),
            focus: None,
            redraw: RedrawOptions {
                agent: String::new(),
                model: String::new(),
                style: StyleChoice::Original,
                content: ContentChoice::Preserve,
                layout: LayoutChoice::Preserve,
                images: ImageChoice::Reuse,
                instructions: String::new(),
            },
            redraw_open: false,
            compare_zoom: 1.0,
            base_revision: None,
            list_page: 0,
        }
    }

    /// Whether work is in flight, so Cancel and Escape must go through [`DocImport::cancel`].
    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            Phase::Probing | Phase::Converting | Phase::Applying
        )
    }

    /// Whether the window holds a document, open or failed, rather than being closed.
    #[allow(dead_code)]
    pub fn is_open(&self) -> bool {
        self.phase != Phase::Closed
    }

    pub fn units(&self) -> &[UnitInfo] {
        self.probe.as_ref().map_or(&[], |p| p.units.as_slice())
    }

    pub fn source(&self) -> Option<SourceToken> {
        self.probe.as_ref().map(|p| p.source)
    }

    /// The keys of the selected units, in source order.
    pub fn selected_keys(&self) -> Vec<String> {
        self.units()
            .iter()
            .zip(&self.selected)
            .filter(|(_, on)| **on)
            .map(|(u, _)| u.key.clone())
            .collect()
    }

    pub fn selected_count(&self) -> usize {
        self.selected.iter().filter(|on| **on).count()
    }

    pub fn mode_of(&self, key: &str) -> Mode {
        self.modes.get(key).copied().unwrap_or(Mode::Automatic)
    }

    pub fn status_of(&self, key: &str) -> Option<&UnitStatus> {
        self.statuses.get(key)
    }

    /// Whether the drawing changed since this review was planned.
    pub fn stale(&self, revision: u64) -> bool {
        self.base_revision != Some(revision)
    }

    pub fn convert_options(&self) -> ConvertOptions {
        self.options.convert()
    }

    /// The reason Apply is refused right now, or `None` when it can run. A stale base is checked by the
    /// caller, which knows the drawing's revision.
    pub fn apply_blocker(&self) -> Option<String> {
        if self.phase != Phase::Review {
            return Some("Convert the selection first".into());
        }
        let keys = self.selected_keys();
        if keys.is_empty() {
            return Some("Select at least one unit".into());
        }
        if keys
            .iter()
            .any(|k| matches!(self.statuses.get(k), Some(UnitStatus::Working) | None))
        {
            return Some("Some units are still converting".into());
        }
        if let Some(key) = keys
            .iter()
            .find(|k| matches!(self.statuses.get(*k), Some(UnitStatus::Failed(_))))
        {
            return Some(format!(
                "{} failed: retry it or exclude it",
                self.label_of(key)
            ));
        }
        for (_, additions) in self.chosen() {
            if let Some(issue) = additions
                .issues
                .iter()
                .find(|i| i.severity == Severity::Block)
            {
                return Some(issue.detail.clone());
            }
        }
        None
    }

    /// The additions Apply would publish, in source order. A unit in Redraw mode uses its redraw when
    /// one is ready and otherwise falls back to its automatic result, as the review says.
    pub fn chosen(&self) -> Vec<(String, &Additions)> {
        let mut out = Vec::new();
        for key in self.selected_keys() {
            let redraw = (self.mode_of(&key) == Mode::Redraw)
                .then(|| self.redrawn.get(&key))
                .flatten();
            if let Some(a) = redraw.or_else(|| self.automatic.get(&key)) {
                out.push((key, a));
            }
        }
        out
    }

    /// The independent original render for a unit, when the backend produced or refused one.
    pub fn reference_of(&self, key: &str) -> Option<&Result<RenderedReference, String>> {
        self.references.get(key)
    }

    /// A unit's printed label, for messages.
    pub fn label_of(&self, key: &str) -> String {
        self.units()
            .iter()
            .find(|u| u.key == key)
            .map(|u| format!("{} {} ({})", u.kind.noun(), u.ordinal, u.label))
            .unwrap_or_else(|| key.to_owned())
    }

    /// Opens the window on `path`, probing it on a worker. Ends any earlier run first.
    pub(crate) fn begin(&mut self, path: PathBuf, revision: u64) -> Result<(), String> {
        let probe_path = path.clone();
        self.begin_probe(Some(path), revision, move |backend, cancel| {
            backend.probe(&probe_path, &cancel)
        })
    }

    /// Opens the window on in-memory `bytes`, probing them on a worker. Ends any earlier run first.
    #[allow(dead_code)]
    pub(crate) fn begin_bytes(
        &mut self,
        name: String,
        format: SourceFormat,
        bytes: Vec<u8>,
        document_revision: u64,
    ) -> Result<(), String> {
        self.begin_probe(None, document_revision, move |backend, cancel| {
            backend.probe_bytes(&name, format, bytes, &cancel)
        })
    }

    fn begin_probe(
        &mut self,
        path: Option<PathBuf>,
        revision: u64,
        work: impl FnOnce(Arc<dyn ImportBackend>, Cancel) -> Result<Probe, Fault> + Send + 'static,
    ) -> Result<(), String> {
        if !self.backend.available() {
            return Err(UNAVAILABLE_REASON.into());
        }
        if self.is_busy() {
            return Err("Import is already working: cancel it first".into());
        }
        self.stop_worker();
        self.clear_document_state();
        self.styles = crate::styles::list();
        self.path = path;
        self.base_revision = Some(revision);
        self.phase = Phase::Probing;
        let (job, generation, tx) = self.new_job();
        let cancel = Cancel::new();
        self.cancel = Some(cancel.clone());
        let backend = self.backend.clone();
        self.spawn(job, generation, tx, move |em| {
            let result = work(backend, cancel).map(Box::new).map_err(fault_text);
            em.send(None, 0, Kind::Probed(result));
        });
        Ok(())
    }

    /// Sets the select-list state for a freshly probed file.
    fn probed(&mut self, probe: Probe) {
        self.selected = probe.units.iter().map(|u| !u.hidden).collect();
        self.options = PlanOptions::for_format(probe.format);
        self.phase = Phase::Select;
        self.probe = Some(probe);
        self.notice = None;
        self.range_error = None;
        self.list_page = 0;
    }

    /// Ticks or unticks one unit. Only while selecting; a review keeps its selection.
    /// Flips one unit's tick. Only while selecting.
    pub fn toggle(&mut self, index: usize) {
        if self.phase == Phase::Select
            && let Some(slot) = self.selected.get_mut(index)
        {
            *slot = !*slot;
        }
    }

    /// Selects every visible unit. Hidden units stay unticked until chosen one by one.
    pub fn select_visible(&mut self) {
        if self.phase != Phase::Select {
            return;
        }
        let visible: Vec<bool> = self.units().iter().map(|u| !u.hidden).collect();
        self.selected = visible;
    }

    pub fn select_none(&mut self) {
        if self.phase == Phase::Select {
            self.selected.iter_mut().for_each(|s| *s = false);
        }
    }

    /// Sets the mode of every selected unit, as the mode cards do. Select only.
    pub fn set_mode_for_selected(&mut self, mode: Mode) {
        if self.phase != Phase::Select {
            return;
        }
        for key in self.selected_keys() {
            self.modes.insert(key, mode);
        }
    }

    pub fn set_show_hidden(&mut self, on: bool) {
        self.show_hidden = on;
    }

    /// Selects exactly the visible units named in the range field. Hidden units named there are
    /// reported, never selected: hidden content needs its own tick.
    pub fn apply_range(&mut self) -> Result<(), String> {
        if self.phase != Phase::Select {
            return Err("Range applies while selecting".into());
        }
        let count = self.units().len() as u32;
        let noun = self
            .units()
            .first()
            .map_or("slide", |u| u.kind.noun())
            .to_owned();
        let text = self.range.text.clone();
        match parse_ranges(&text, count, &noun) {
            Ok(ordinals) => {
                let units: Vec<(u32, bool)> =
                    self.units().iter().map(|u| (u.ordinal, u.hidden)).collect();
                let mut hidden_named = 0;
                for (i, (ordinal, hidden)) in units.iter().enumerate() {
                    if *hidden {
                        if ordinals.contains(ordinal) {
                            hidden_named += 1;
                        }
                        continue;
                    }
                    self.selected[i] = ordinals.contains(ordinal);
                }
                self.range_error = (hidden_named > 0).then(|| {
                    format!(
                        "{hidden_named} hidden {noun}{} not selected: tick {} to include {}",
                        if hidden_named == 1 { " was" } else { "s were" },
                        if hidden_named == 1 { "it" } else { "them" },
                        if hidden_named == 1 { "it" } else { "them" },
                    )
                });
                Ok(())
            }
            Err(message) => {
                self.range_error = Some(message.clone());
                Err(message)
            }
        }
    }

    pub fn set_scenes(&mut self, on: bool) {
        if self.options.scenes != on {
            self.options.scenes = on;
            self.invalidate_conversions();
        }
    }

    pub fn set_notes(&mut self, on: bool) {
        if self.options.notes != on {
            self.options.notes = on;
            self.invalidate_conversions();
        }
    }

    pub fn set_pdf_mode(&mut self, mode: PdfMode) {
        if self.options.pdf_mode != mode {
            self.options.pdf_mode = mode;
            self.invalidate_conversions();
        }
    }

    /// Placement only: moves finished units, reruns nothing.
    pub fn set_arrange(&mut self, arrange: Arrange) {
        self.options.arrange = arrange;
    }

    pub fn set_columns(&mut self, columns: Option<u32>) {
        self.options.columns = columns;
    }

    /// Scene and notes changes make every conversion stale. Excluded units stay excluded.
    fn invalidate_conversions(&mut self) {
        self.automatic.clear();
        self.redrawn.clear();
        self.statuses
            .retain(|_, status| *status == UnitStatus::Excluded);
    }

    /// Chooses the automatic result for a unit, keeping any redraw for later.
    pub fn use_automatic(&mut self, key: &str) {
        if self.phase != Phase::Review {
            return;
        }
        self.modes.insert(key.to_owned(), Mode::Automatic);
        if self.automatic.contains_key(key) {
            self.statuses.insert(key.to_owned(), UnitStatus::Ready);
        }
    }

    /// Takes a unit out of this import. The conversion stays cached in case it is ticked again.
    pub fn exclude(&mut self, key: &str) {
        if let Some(index) = self.units().iter().position(|u| u.key == key) {
            self.selected[index] = false;
            self.statuses.insert(key.to_owned(), UnitStatus::Excluded);
        }
    }

    /// Starts converting the selection. Results already present are reused.
    pub fn convert_selected(&mut self) -> Result<(), String> {
        if !matches!(self.phase, Phase::Select | Phase::Review) {
            return Err("Nothing to convert right now".into());
        }
        if self.selected_count() == 0 {
            return Err("Select at least one unit to import".into());
        }
        let mut work: Vec<(String, Mode)> = Vec::new();
        let keys = self.selected_keys();
        for key in &keys {
            if !self.automatic.contains_key(key) {
                work.push((key.clone(), Mode::Automatic));
            }
        }
        for key in &keys {
            if self.mode_of(key) == Mode::Redraw && !self.redrawn.contains_key(key) {
                work.push((key.clone(), Mode::Redraw));
            }
        }
        if work.is_empty() {
            self.phase = Phase::Review;
            self.focus = keys.first().cloned();
            return Ok(());
        }
        self.spawn_conversion(work)
    }

    /// Retries one failed unit: its automatic conversion, or only its redraw.
    pub fn retry(&mut self, key: &str) -> Result<(), String> {
        if self.phase != Phase::Review {
            return Err("Retry from the review".into());
        }
        let mode = match self.statuses.get(key) {
            Some(UnitStatus::Failed(_)) => Mode::Automatic,
            Some(UnitStatus::RedrawFailed(_)) => Mode::Redraw,
            _ => return Err("This unit has nothing to retry".into()),
        };
        *self.attempts.entry(key.to_owned()).or_insert(0) += 1;
        self.spawn_conversion(vec![(key.to_owned(), mode)])
    }

    /// Runs an AI redraw of one unit from the review, replacing any earlier redraw of it.
    pub fn run_redraw(&mut self, key: &str) -> Result<(), String> {
        if self.phase != Phase::Review {
            return Err("Run the redraw from the review".into());
        }
        if !self.backend.redraw_available() {
            return Err("AI redraw is not available: set up an agent first".into());
        }
        let instructions = self.instructions.text.clone();
        if instructions.chars().count() > super::bridge::MAX_INSTRUCTIONS {
            return Err(format!(
                "Instructions are longer than {} characters",
                super::bridge::MAX_INSTRUCTIONS
            ));
        }
        self.redraw.instructions = instructions;
        self.modes.insert(key.to_owned(), Mode::Redraw);
        self.redrawn.remove(key);
        *self.attempts.entry(key.to_owned()).or_insert(0) += 1;
        let mut work = Vec::new();
        if !self.automatic.contains_key(key) {
            work.push((key.to_owned(), Mode::Automatic));
        }
        work.push((key.to_owned(), Mode::Redraw));
        self.spawn_conversion(work)
    }

    /// The AI controls, frozen for the next run. Changing them drops the redraws they shaped.
    pub fn set_redraw_style(&mut self, style: StyleChoice) {
        self.redraw.style = style;
        self.drop_redraws();
    }

    pub fn set_redraw_content(&mut self, content: ContentChoice) {
        self.redraw.content = content;
        self.drop_redraws();
    }

    pub fn set_redraw_layout(&mut self, layout: LayoutChoice) {
        self.redraw.layout = layout;
        self.drop_redraws();
    }

    pub fn set_redraw_images(&mut self, images: ImageChoice) {
        self.redraw.images = images;
        self.drop_redraws();
    }

    fn drop_redraws(&mut self) {
        self.redrawn.clear();
        self.statuses
            .retain(|_, s| !matches!(s, UnitStatus::Redrawn | UnitStatus::RedrawFailed(_)));
    }

    /// Moves back to Select. Results stay; a changed selection converts only what is new.
    pub fn back(&mut self) {
        if self.phase == Phase::Review {
            self.phase = Phase::Select;
        }
    }

    /// A new drawing revision arrived: the review is planned again against it.
    pub fn replan(&mut self, revision: u64) {
        self.base_revision = Some(revision);
        self.notice = Some("Replanned against the drawing as it is now".into());
    }

    /// Stops all work and forgets the document. Returns the source to release, if any. Late events are
    /// dropped because the job is cleared. Nothing in the drawing is touched.
    pub(crate) fn cancel(&mut self) -> Option<SourceToken> {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
        let source = self.source();
        self.stop_worker();
        self.clear_document_state();
        self.phase = Phase::Closed;
        self.path = None;
        self.probe = None;
        source
    }

    /// Whether `phase` allows Apply right now.
    pub fn can_apply(&self) -> bool {
        self.phase == Phase::Review
    }

    /// A worker failed to start or the probe failed: the window shows why.
    fn fail(&mut self, message: String) {
        self.phase = Phase::Failed;
        self.notice = Some(message);
    }

    pub fn set_applying(&mut self) {
        self.phase = Phase::Applying;
    }

    /// Parks an Apply that could not commit: back in Review, with the reason shown.
    pub(crate) fn apply_refused(&mut self, reason: String) {
        self.phase = Phase::Review;
        self.notice = Some(reason);
    }

    /// Changes which page of the select list is shown.
    pub fn page(&mut self, by: isize) {
        let pages = self.units().len().div_ceil(LIST_PAGE).max(1);
        let next = (self.list_page as isize + by).clamp(0, pages as isize - 1);
        self.list_page = next as usize;
    }

    /// Drains worker events and applies the ones that belong to the current run.
    pub(crate) fn poll(&mut self) -> bool {
        let events: Vec<Event> = match &self.rx {
            Some(rx) => rx.try_iter().collect(),
            None => return false,
        };
        let mut changed = false;
        for ev in events {
            if self.accept(&ev) {
                self.apply_event(ev);
                changed = true;
            }
        }
        changed
    }

    /// Whether an event belongs to the run that is current right now.
    pub(crate) fn accept(&mut self, ev: &Event) -> bool {
        if self.job != Some(ev.job) || ev.generation != self.generation || ev.seq <= self.last_seq {
            return false;
        }
        if let Some(unit) = &ev.unit
            && self.attempts.get(unit).copied().unwrap_or(0) != ev.attempt
        {
            return false;
        }
        self.last_seq = ev.seq;
        true
    }

    fn apply_event(&mut self, ev: Event) {
        let Event { unit, kind, .. } = ev;
        match kind {
            Kind::Probed(Ok(probe)) => self.probed(*probe),
            Kind::Probed(Err(message)) => self.fail(message),
            Kind::Converted { mode, result } => {
                let Some(unit) = unit else { return };
                match (mode, result) {
                    (Mode::Automatic, Ok(additions)) => {
                        self.automatic.insert(unit.clone(), *additions);
                        self.statuses.insert(unit, UnitStatus::Ready);
                    }
                    (Mode::Redraw, Ok(additions)) => {
                        self.redrawn.insert(unit.clone(), *additions);
                        self.statuses.insert(unit, UnitStatus::Redrawn);
                    }
                    (Mode::Automatic, Err(message)) => {
                        self.statuses.insert(unit, UnitStatus::Failed(message));
                    }
                    (Mode::Redraw, Err(message)) => {
                        self.statuses
                            .insert(unit, UnitStatus::RedrawFailed(message));
                    }
                }
            }
            Kind::Reference(result) => {
                let Some(unit) = unit else { return };
                self.references
                    .insert(unit, result.map(|reference| *reference));
            }
            Kind::Finished => {
                if self.phase != Phase::Converting {
                    return;
                }
                // A worker that stopped early (panic, lost backend) leaves no silent gap.
                for key in self.selected_keys() {
                    if self.statuses.get(&key) == Some(&UnitStatus::Working) {
                        self.statuses.insert(
                            key,
                            UnitStatus::Failed("Interrupted before it finished".into()),
                        );
                    }
                }
                self.focus = self
                    .selected_keys()
                    .into_iter()
                    .find(|k| self.statuses.contains_key(k));
                self.phase = Phase::Review;
            }
        }
    }

    /// Starts one conversion worker over `work`, in the order given.
    fn spawn_conversion(&mut self, work: Vec<(String, Mode)>) -> Result<(), String> {
        let source = self.source().ok_or("No file is open")?;
        let (job, generation, tx) = self.new_job();
        for (key, _) in &work {
            self.statuses.insert(key.clone(), UnitStatus::Working);
        }
        let cancel = Cancel::new();
        self.cancel = Some(cancel.clone());
        self.phase = Phase::Converting;
        self.notice = None;
        let backend = self.backend.clone();
        let options = self.convert_options();
        let redraw = self.redraw.clone();
        let queue: Vec<(String, u32, Mode)> = work
            .into_iter()
            .map(|(key, mode)| {
                let attempt = self.attempts.get(&key).copied().unwrap_or(0);
                (key, attempt, mode)
            })
            .collect();
        self.spawn(job, generation, tx, move |em| {
            for (key, attempt, mode) in queue {
                if cancel.is_cancelled() {
                    break;
                }
                let redraw_options = (mode == Mode::Redraw).then_some(&redraw);
                if mode == Mode::Automatic {
                    let reference = backend
                        .reference(source, &key, &cancel)
                        .map(Box::new)
                        .map_err(fault_text);
                    em.send(Some(key.as_str()), attempt, Kind::Reference(reference));
                }
                let result = backend
                    .convert(source, &key, mode, options, redraw_options, &cancel)
                    .map(Box::new)
                    .map_err(fault_text);
                em.send(
                    Some(key.as_str()),
                    attempt,
                    Kind::Converted { mode, result },
                );
            }
            em.send(None, 0, Kind::Finished);
        });
        Ok(())
    }

    /// A new job: a fresh identity and generation, and a channel of its own. Earlier workers keep
    /// sending into a channel nobody reads.
    fn new_job(&mut self) -> (JobId, u64, Sender<Event>) {
        let job = JobId::next();
        self.generation += 1;
        self.job = Some(job);
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        (job, self.generation, tx)
    }

    fn spawn(
        &mut self,
        job: JobId,
        generation: u64,
        tx: Sender<Event>,
        body: impl FnOnce(&mut Emitter) + Send + 'static,
    ) {
        let mut emitter = Emitter {
            tx,
            job,
            generation,
            seq: self.seq.clone(),
            waker: self.waker.clone(),
            finished: false,
        };
        let spawned = std::thread::Builder::new()
            .name("crtalo-import".into())
            .spawn(move || body(&mut emitter));
        match spawned {
            Ok(handle) => self.worker = Some(handle),
            Err(e) => self.fail(format!("Could not start the import: {e}")),
        }
    }

    /// Tests: waits for the current worker to finish, then applies what it reported.
    #[cfg(test)]
    pub(crate) fn settle(&mut self) {
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        self.poll();
    }

    /// Detaches the worker. A running worker finishes on its own and its events are dropped.
    fn stop_worker(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
        self.worker = None;
        self.rx = None;
        self.job = None;
        self.cancel = None;
    }

    fn clear_document_state(&mut self) {
        self.probe = None;
        self.selected.clear();
        self.range = TextEdit::new("");
        self.range_error = None;
        self.notice = None;
        self.modes.clear();
        self.statuses.clear();
        self.automatic.clear();
        self.redrawn.clear();
        self.references.clear();
        self.attempts.clear();
        self.focus = None;
        self.list_page = 0;
    }
}

/// How a worker reports. Sends an event tagged with its job and generation, and wakes the window.
/// Dropping it before a `Finished` (say, the worker panicked) still sends `Finished`.
pub(crate) struct Emitter {
    tx: Sender<Event>,
    job: JobId,
    generation: u64,
    seq: Arc<AtomicU64>,
    waker: SharedWake,
    finished: bool,
}

impl Emitter {
    fn send(&mut self, unit: Option<&str>, attempt: u32, kind: Kind) {
        if matches!(kind, Kind::Finished) {
            self.finished = true;
        }
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let event = Event {
            job: self.job,
            generation: self.generation,
            unit: unit.map(str::to_owned),
            attempt,
            seq,
            kind,
        };
        // A closed channel means the window moved on: nothing to report.
        let _ = self.tx.send(event);
        ai::wake(&self.waker);
    }
}

impl Drop for Emitter {
    fn drop(&mut self) {
        if !self.finished {
            self.send(None, 0, Kind::Finished);
        }
    }
}

/// The text a fault shows in the window.
pub fn fault_text(fault: Fault) -> String {
    match fault {
        Fault::Unavailable(message) | Fault::Failed(message) => message,
        Fault::Cancelled => "Cancelled".into(),
    }
}

/// Reads a range field such as `2, 5-7` against `count` units. Numbers are 1-based and inclusive.
/// Empty input, reversed ranges and numbers outside the source are errors, never silently clipped.
pub fn parse_ranges(text: &str, count: u32, noun: &str) -> Result<Vec<u32>, String> {
    let mut out = BTreeSet::new();
    for part in text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty())
    {
        let (from, to) = part.split_once(['-', '–']).unwrap_or((part, part));
        let (Ok(a), Ok(b)) = (from.parse::<u32>(), to.parse::<u32>()) else {
            return Err(format!("“{part}” is not a {noun} number. Try 2, 5-7"));
        };
        if a > b {
            return Err(format!(
                "{part} runs backwards: write the smaller number first"
            ));
        }
        if a < 1 || b > count {
            return Err(format!("{noun} numbers run from 1 to {count}"));
        }
        out.extend(a..=b);
    }
    if out.is_empty() {
        return Err(format!("Type {noun} numbers, such as 2, 5-7"));
    }
    Ok(out.into_iter().collect())
}
