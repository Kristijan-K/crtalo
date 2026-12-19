//! Glue between an AI unit redraw and the shared agent client.
//!
//! Each unit run is an ordinary `ai::Request` built from the unit's sanitized packet: the unit's
//! own draft as the document, its editable ids as the selection, the unit region, and a private
//! asset folder for the run. Events come back on a channel that only this provider reads. So a
//! run cannot reach the editor's Store, its auto-commit path or the drawing's own assets; the
//! host decides what to do with an accepted answer.
//!
//! Images an answer draws are checked before the verifier sees them: the file name must be the
//! SHA-256 of the bytes, the type must be an allowed one, and the size and dimensions must be in
//! bounds. Only then are they copied into the job's private asset folder.
#![allow(dead_code)] // The UI host that starts units is not wired into the app yet.

use super::*;
use crate::agents::Agent;
use crate::doc_import::redraw::job::{Backend, Choice, Job, Notice, Provider, Reply, Status};
use crate::doc_import::redraw::packet::{
    Packet, ReferenceImage, UnitSource, repair_prompt, visible_ids,
};
use crate::doc_import::redraw::policy::Options;
use crate::doc_import::redraw::scheduler::Config;
use crate::doc_import::redraw::verify::Issue;
use crate::scene::{Patch, valid_asset};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Largest raster image accepted, in bytes (the drawing format's per-image limit).
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
/// Largest SVG accepted, in bytes.
pub const MAX_SVG_BYTES: u64 = 4 * 1024 * 1024;
/// Largest raster side, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 8_192;
/// Largest raster area, in pixels.
pub const MAX_IMAGE_PIXELS: u64 = 48_000_000;

struct Pending {
    events: Receiver<Event>,
    dir: PathBuf,
    files: Vec<PathBuf>,
}

/// Runs unit redraws on one agent client. `work` is the job's private folder.
pub struct UnitProvider {
    client: Client,
    work: PathBuf,
    pending: HashMap<String, Pending>,
}

impl UnitProvider {
    pub fn new(client: Client, work: PathBuf) -> Result<Self, String> {
        render::private_directory(&work)?;
        Ok(Self {
            client,
            work,
            pending: HashMap::new(),
        })
    }

    /// Creates a provider that runs units on `agent` for this run, without changing the caller's
    /// saved settings on `client`.
    pub fn for_agent(mut client: Client, work: PathBuf, agent: Agent) -> Result<Self, String> {
        client.settings.agent = agent;
        Self::new(client, work)
    }

    /// Where a validated asset of an accepted answer is kept until the host applies it.
    pub fn asset_path(&self, name: &str) -> PathBuf {
        self.work.join("assets").join(name)
    }
}

impl Provider for UnitProvider {
    fn backend(&self) -> Backend {
        // Every backend runs one unit at a time. The agent processes are not shared between units.
        Backend {
            key: self.client.settings.agent.slug().to_owned(),
            concurrent: false,
        }
    }

    fn start(
        &mut self,
        packet: &Packet,
        attempt: u32,
        repair: &[String],
    ) -> Result<String, String> {
        let dir = self.work.join(format!(
            "u{}-{}-a{attempt}",
            packet.ordinal,
            hex(&packet.digest[..4])
        ));
        if let Err(message) = stage_run_files(&self.work, packet, &dir) {
            let _ = fs::remove_dir_all(&dir);
            return Err(message);
        }
        let text = if repair.is_empty() {
            packet.prompt.clone()
        } else {
            repair_prompt(&packet.prompt, repair)
        };
        let request = request_for(packet, text, dir.clone());
        let (tx, events) = channel();
        let id = match self.client.submit(request, tx, Arc::default()) {
            Ok(id) => id,
            Err(message) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(message);
            }
        };
        self.pending.insert(
            id.clone(),
            Pending {
                events,
                dir,
                files: Vec::new(),
            },
        );
        Ok(id)
    }

    fn poll(&mut self, session: &str) -> Option<Reply> {
        let mut pending = self.pending.remove(session)?;
        loop {
            match pending.events.try_recv() {
                Ok(Event::Assets { files, .. }) => pending.files.extend(files),
                Ok(Event::Finished { patch, .. }) => return Some(self.finish(&pending, patch)),
                Ok(Event::Failed { message, .. }) => {
                    let _ = fs::remove_dir_all(&pending.dir);
                    return Some(Reply::Failed(message));
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => {
                    self.pending.insert(session.to_owned(), pending);
                    return None;
                }
                Err(TryRecvError::Disconnected) => {
                    let _ = fs::remove_dir_all(&pending.dir);
                    return Some(Reply::Failed("The agent stopped without an answer".into()));
                }
            }
        }
    }

    fn interrupt(&mut self, session: &str) {
        if let Some(pending) = self.pending.remove(session) {
            let _ = fs::remove_dir_all(&pending.dir);
        }
        self.client.cancel(session);
    }

    fn set_paused(&mut self, session: &str, paused: bool) {
        if paused {
            self.client.pause(session);
        } else {
            self.client.resume(session);
        }
    }
}

impl Drop for UnitProvider {
    fn drop(&mut self) {
        let sessions: Vec<String> = self.pending.keys().cloned().collect();
        for session in sessions {
            if let Some(pending) = self.pending.remove(&session) {
                let _ = fs::remove_dir_all(&pending.dir);
            }
            self.client.cancel(&session);
        }
    }
}

impl UnitProvider {
    fn finish(&self, pending: &Pending, patch: Option<Patch>) -> Reply {
        let mut produced = BTreeSet::new();
        for file in &pending.files {
            match stage_asset(&self.work, file) {
                Ok(name) => {
                    produced.insert(name);
                }
                Err(message) => {
                    let _ = fs::remove_dir_all(&pending.dir);
                    return Reply::Failed(message);
                }
            }
        }
        let _ = fs::remove_dir_all(&pending.dir);
        Reply::Finished { patch, produced }
    }
}

/// The `ai::Request` for one packet. The run sees only the unit: its draft, its editable ids,
/// its region and its own asset folder.
pub fn request_for(packet: &Packet, text: String, assets: PathBuf) -> Request {
    let [left, top, right, bottom] = packet.region;
    Request {
        document: packet.draft.clone(),
        revision: 0,
        selection: packet.editable.iter().cloned().collect(),
        pointer: [(left + right) / 2.0, (top + bottom) / 2.0],
        window: [right - left, bottom - top],
        dark: false,
        text,
        mode: Mode::Tidy,
        model: packet.options.model.clone(),
        assets: Some(assets),
        region: Some(packet.region),
        style: packet.options.style.clone(),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Validates one image an answer drew and stores it under its own name in `work/assets`.
///
/// The name must be `sha256-<hex>.<ext>` with `<hex>` the SHA-256 of the bytes, the extension must
/// be png, jpg, webp or svg, and the size and dimensions must be in bounds. An existing file of the
/// same name must hold the same bytes, so a checked write never overwrites other content.
pub fn stage_asset(work: &Path, file: &Path) -> Result<String, String> {
    let (name, bytes) = read_asset(file)?;
    let dir = work.join("assets");
    render::private_directory(&dir)?;
    let target = dir.join(&name);
    if target.exists() {
        let existing = fs::read(&target).map_err(|_| "A staged image cannot be read")?;
        if existing != bytes {
            return Err("A staged image with this name holds different bytes".into());
        }
    } else {
        render::write_private(&target, &bytes)?;
    }
    Ok(name)
}

fn read_asset(file: &Path) -> Result<(String, Vec<u8>), String> {
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("An image has no usable file name")?
        .to_owned();
    if !valid_asset(&name) {
        return Err("An image name is not a content hash with an allowed extension".into());
    }
    let meta = fs::symlink_metadata(file).map_err(|_| "An image is missing")?;
    if !meta.is_file() {
        return Err("An image is not a regular file".into());
    }
    let ext = name.rsplit('.').next().unwrap_or_default().to_owned();
    let limit = if ext == "svg" {
        MAX_SVG_BYTES
    } else {
        MAX_IMAGE_BYTES
    };
    if meta.len() > limit {
        return Err("An image is too large".into());
    }
    let bytes = fs::read(file).map_err(|_| "An image cannot be read")?;
    let claimed = name
        .strip_prefix("sha256-")
        .and_then(|rest| rest.split('.').next())
        .unwrap_or_default();
    if hex(&Sha256::digest(&bytes)) != claimed {
        return Err("An image's bytes do not match its name".into());
    }
    if ext != "svg" {
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|_| "An image cannot be read")?
            .into_dimensions()
            .map_err(|_| "An image's dimensions cannot be read")?;
        if w == 0
            || h == 0
            || w > MAX_IMAGE_SIDE
            || h > MAX_IMAGE_SIDE
            || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS
        {
            return Err("An image is larger than the allowed dimensions".into());
        }
    }
    Ok((name, bytes))
}

fn write_run_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let target = dir.join(name);
    if target.exists() {
        let existing = fs::read(&target).map_err(|_| "A staged run file cannot be read")?;
        if existing != bytes {
            return Err("A staged run file with this name holds different bytes".into());
        }
    } else {
        render::write_private(&target, bytes)?;
    }
    Ok(())
}

/// Copies the approved assets and optional reference image for one attempt into its private asset
/// folder. Only names the packet allowlisted are copied, so a run never sees another unit's files.
fn stage_run_files(work: &Path, packet: &Packet, dir: &Path) -> Result<(), String> {
    render::private_directory(dir)?;
    for name in &packet.assets {
        if !valid_asset(name) {
            return Err(format!(
                "Approved asset {name} is not a content hash with an allowed extension"
            ));
        }
        let source = work.join("assets").join(name);
        let (checked, bytes) = read_asset(&source).map_err(|_| {
            format!("Approved asset {name} is missing or invalid in the unit work folder")
        })?;
        if checked != *name {
            return Err(format!(
                "Approved asset {name} does not match its file name"
            ));
        }
        write_run_file(dir, name, &bytes)?;
    }
    if let Some(reference) = &packet.reference {
        write_run_file(dir, reference.asset(), reference.bytes())?;
    }
    Ok(())
}

// ---- public one-unit API -------------------------------------------------------------------

/// Cooperative cancellation handle for an isolated unit redraw.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the run to stop and fall back to the automatic draft.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// Inputs for one isolated AI unit redraw.
///
/// `document` is the unit's own page-local draft, never the active drawing. The options freeze
/// content/layout/images rules plus model, style, instructions and approved numbers. The run is
/// confined to `region` and may change only `editable` ids; approved `assets` are copied into the
/// run's private asset folder from `work/assets`, and an optional `reference` image is available
/// for inspection only. Nothing here writes a Store, commits a patch or touches the active
/// drawing; applying the returned elements is the host's job.
#[derive(Clone, Debug)]
pub struct UnitRequest {
    /// Opaque unit key; empty becomes `"unit"`.
    pub key: String,
    /// 1-based unit ordinal; zero becomes 1.
    pub ordinal: u32,
    /// Display label used as the packet title; empty becomes `Unit <ordinal>`.
    pub label: String,
    /// The unit's local document. Hidden elements and scenes are stripped from the packet.
    pub document: Document,
    /// `[left, top, right, bottom]` in the unit's coordinates the answer may change inside.
    pub region: [f32; 4],
    /// Element ids the agent may change or delete.
    pub editable: BTreeSet<String>,
    /// Approved asset names (`sha256-<hex>.<ext>`) staged in `work/assets`.
    pub assets: BTreeSet<String>,
    /// Redraw options including content/layout/images, model, style, instructions, approved numbers.
    pub options: Options,
    /// Configured agent backend for this unit.
    pub agent: Agent,
    /// Optional approved reference image to compare against, never placeable in an element.
    pub reference: Option<ReferenceImage>,
}

impl UnitRequest {
    /// Builds a request with every visible non-scene element editable, key `"unit"`, ordinal 1 and
    /// the document title as the label. The caller supplies the unit region, options and agent.
    pub fn new(document: Document, region: [f32; 4], options: Options, agent: Agent) -> Self {
        let label = if document.meta.title.trim().is_empty() {
            "Unit".to_owned()
        } else {
            document.meta.title.clone()
        };
        let editable = visible_ids(&document);
        Self {
            key: "unit".into(),
            ordinal: 1,
            label,
            document,
            region,
            editable,
            assets: BTreeSet::new(),
            options,
            agent,
            reference: None,
        }
    }

    /// Wraps an existing packet source without changing its editable ids, assets or reference.
    pub fn from_source(source: UnitSource, options: Options, agent: Agent) -> Self {
        Self {
            key: source.key,
            ordinal: source.ordinal,
            label: source.label,
            document: source.document,
            region: source.region,
            editable: source.editable,
            assets: source.assets,
            options,
            agent,
            reference: source.reference,
        }
    }

    /// Replaces the ids the answer may change or delete.
    pub fn with_editable<I, S>(mut self, editable: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.editable = editable.into_iter().map(Into::into).collect();
        self
    }

    /// Replaces the approved asset names. They must be staged in `work/assets`.
    pub fn with_assets<I, S>(mut self, assets: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.assets = assets.into_iter().map(Into::into).collect();
        self
    }

    /// Sets `options.model` (empty means the saved default for the chosen agent).
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.options.model = model.into();
        self
    }

    /// Sets `options.instructions` (bounded when the request is validated/started).
    pub fn with_instructions(mut self, instructions: impl Into<String>) -> Self {
        self.options.instructions = instructions.into();
        self
    }

    /// Adds an approved reference image for comparison only.
    pub fn with_reference(mut self, reference: ReferenceImage) -> Self {
        self.reference = Some(reference);
        self
    }

    /// Reads and validates an approved reference image file for comparison only.
    pub fn with_reference_path(mut self, path: &Path) -> Result<Self, String> {
        self.reference = Some(ReferenceImage::from_path(path)?);
        Ok(self)
    }

    /// Validates raw reference image bytes (PNG, JPEG or WebP) for comparison only.
    pub fn with_reference_bytes(mut self, bytes: Vec<u8>) -> Result<Self, String> {
        self.reference = Some(ReferenceImage::from_bytes(bytes)?);
        Ok(self)
    }

    fn into_source_and_options(self) -> (UnitSource, Options, Agent) {
        let ordinal = if self.ordinal == 0 { 1 } else { self.ordinal };
        let key = if self.key.trim().is_empty() {
            "unit".to_owned()
        } else {
            self.key
        };
        let label = if self.label.trim().is_empty() {
            format!("Unit {ordinal}")
        } else {
            self.label
        };
        let source = UnitSource {
            key,
            ordinal,
            label,
            region: self.region,
            document: self.document,
            editable: self.editable,
            assets: self.assets,
            reference: self.reference,
        };
        (source, self.options, self.agent)
    }
}

/// How one isolated unit redraw ended.
#[derive(Clone, Debug, PartialEq)]
pub enum UnitStatus {
    /// A verified AI answer; `elements` are its result.
    Ai,
    /// Verification rejected the answer after the repair attempt; automatic kept.
    Rejected,
    /// The attempt deadline passed; automatic kept.
    TimedOut,
    /// The agent could not run or could not answer; automatic kept.
    Failed(String),
    /// The person cancelled; automatic kept.
    Cancelled,
}

/// Result of one isolated unit redraw.
///
/// `elements` and `issues` are the host-facing result: on [`UnitStatus::Ai`] they are the verified
/// elements and an empty issue list, otherwise `elements` is the unit's unchanged automatic draft
/// and `issues` lists every rejection reason (when verification rejected an answer). This type
/// and the API that returns it never write a Store, commit a patch or touch the active drawing.
#[derive(Clone, Debug)]
pub struct UnitOutcome {
    pub status: UnitStatus,
    /// The elements to use: verified AI elements, or the automatic draft's elements on fallback.
    pub elements: Vec<Element>,
    /// The document those elements belong to (verified result or automatic draft).
    pub document: Document,
    /// Verified patch when accepted; None when the automatic draft was kept.
    pub patch: Option<Patch>,
    /// Asset names referenced by `document`.
    pub assets: Vec<String>,
    /// Every verification problem from a rejected answer; empty otherwise.
    pub issues: Vec<Issue>,
    /// Why the automatic draft was kept, when the answer was not accepted.
    pub fallback_reason: Option<String>,
    /// The unit's automatic draft, always kept separately for comparison/reset.
    pub automatic: Document,
}

impl UnitOutcome {
    /// True when a verified AI answer is being returned.
    pub fn accepted(&self) -> bool {
        matches!(self.status, UnitStatus::Ai)
    }

    pub fn into_elements(self) -> Vec<Element> {
        self.elements
    }
}

/// Handle for one isolated unit redraw.
///
/// Drive it with [`UnitRedraw::tick`] from the UI's existing poll loop, or call [`UnitRedraw::run`]
/// on a worker thread. It never writes a Store, never commits a patch and never touches the active
/// drawing; the host applies [`UnitOutcome::elements`] through its own reviewed path.
pub struct UnitRedraw {
    job: Job,
    ordinal: u32,
    automatic: Document,
}

impl UnitRedraw {
    /// Creates a one-unit redraw over any [`Provider`] (tests use a fake; the app uses
    /// [`UnitProvider`] via [`UnitRedraw::from_client`]).
    pub fn with_provider(
        provider: Box<dyn Provider>,
        request: UnitRequest,
        config: Config,
    ) -> Result<Self, String> {
        let ordinal = if request.ordinal == 0 {
            1
        } else {
            request.ordinal
        };
        let automatic = request.document.clone();
        let (source, options, _agent) = request.into_source_and_options();
        let job = Job::new(vec![source], options, provider, config, None)?;
        Ok(Self {
            job,
            ordinal,
            automatic,
        })
    }

    /// Creates a one-unit redraw that runs the existing [`ai::Client`] with the unit's isolated
    /// request and scope: the unit draft as document, its editable ids as selection, its region
    /// and a private asset folder for the attempt. `work` is the job's private folder; approved
    /// assets are read from `work/assets` and produced assets are staged there.
    pub fn from_client(
        client: &Client,
        work: &Path,
        request: UnitRequest,
        config: Config,
    ) -> Result<Self, String> {
        let agent = request.agent;
        let provider = UnitProvider::for_agent(client.clone(), work.to_path_buf(), agent)?;
        Self::with_provider(Box::new(provider), request, config)
    }

    /// Advances the redraw at `now`, enforcing the attempt deadline and taking in replies.
    pub fn tick(&mut self, now: Instant) -> Vec<Notice> {
        self.job.tick(now)
    }

    /// The unit's current status while running or after it ends.
    pub fn status(&self) -> Option<Status> {
        self.job.status(self.ordinal)
    }

    /// True once the unit has ended and [`UnitRedraw::outcome`] can be read.
    pub fn is_settled(&self) -> bool {
        self.job.settled()
    }

    /// Cancels the unit if it is still pending or running. Its session is interrupted and any
    /// late answer is dropped.
    pub fn cancel(&mut self) -> Notice {
        self.job.cancel(self.ordinal)
    }

    /// Cancels the unit if needed and returns the resulting outcome; a cancelled unit falls back
    /// to its automatic draft with [`UnitStatus::Cancelled`].
    pub fn cancel_now(&mut self) -> Result<UnitOutcome, String> {
        if !self.job.settled() {
            self.job.cancel(self.ordinal);
        }
        self.outcome()
    }

    /// The finished outcome. Returns an error while the unit is still pending or running.
    pub fn outcome(&self) -> Result<UnitOutcome, String> {
        if !self.job.settled() {
            return Err("The unit redraw is still running".into());
        }
        let choices = self.job.final_choices()?;
        let (_, choice) = choices
            .into_iter()
            .find(|(ordinal, _)| *ordinal == self.ordinal)
            .ok_or("The unit result is missing")?;
        match choice {
            Choice::Ai(accepted) => Ok(UnitOutcome {
                status: UnitStatus::Ai,
                elements: accepted.document.elements.clone(),
                document: accepted.document.clone(),
                patch: Some(accepted.patch.clone()),
                assets: accepted.assets.clone(),
                issues: Vec::new(),
                fallback_reason: None,
                automatic: self.automatic.clone(),
            }),
            Choice::Automatic(document, reason) => {
                let (status, issues) = match self.job.status(self.ordinal) {
                    Some(Status::Rejected(issues)) => (UnitStatus::Rejected, issues),
                    Some(Status::TimedOut) => (UnitStatus::TimedOut, Vec::new()),
                    Some(Status::Failed(message)) => (UnitStatus::Failed(message), Vec::new()),
                    Some(Status::Cancelled) | Some(Status::Excluded) | None => {
                        (UnitStatus::Cancelled, Vec::new())
                    }
                    Some(_) => (UnitStatus::Failed(reason.clone()), Vec::new()),
                };
                Ok(UnitOutcome {
                    status,
                    elements: document.elements.clone(),
                    document: document.clone(),
                    patch: None,
                    assets: document_assets(document),
                    issues,
                    fallback_reason: Some(reason),
                    automatic: self.automatic.clone(),
                })
            }
        }
    }

    /// Runs until the unit ends, times out or `cancel` is set, then returns its outcome (with the
    /// automatic draft as the fallback whenever no verified answer is available).
    pub fn run(mut self, cancel: Option<&CancelToken>) -> Result<UnitOutcome, String> {
        loop {
            if cancel.is_some_and(CancelToken::is_cancelled) && !self.job.settled() {
                self.job.cancel(self.ordinal);
            }
            if !self.job.settled() {
                self.tick(Instant::now());
            }
            if self.job.settled() {
                return self.outcome();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Redraws one unit in isolation using the existing [`ai::Client`] and returns the verified
/// resulting elements and issues, or the automatic fallback. Blocks the calling thread until the
/// unit ends, times out or `cancel` is set; never commits or touches the active drawing.
pub fn redraw_unit(
    client: &Client,
    work: &Path,
    request: UnitRequest,
    config: Config,
    cancel: Option<&CancelToken>,
) -> Result<UnitOutcome, String> {
    UnitRedraw::from_client(client, work, request, config)?.run(cancel)
}

fn document_assets(document: &Document) -> Vec<String> {
    let mut assets = BTreeSet::new();
    for element in &document.elements {
        if let Some(image) = &element.image {
            assets.insert(image.asset.clone());
        }
    }
    assets.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Agent;
    use crate::doc_import::redraw::job::{Backend, Provider};
    use crate::doc_import::redraw::packet::{ReferenceImage, UnitSource, build};
    use crate::doc_import::redraw::policy::{Images, Layout, Options};
    use crate::doc_import::redraw::scheduler::ATTEMPT_DEADLINE;
    use crate::scene::{Document, Element, ImageData, Patch};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("crtalo-si-ai-{name}-{}", Uuid::new_v4().simple()))
    }

    fn unit_element(id: &str, kind: &str, x: f32, y: f32, label: &str) -> Element {
        let mut e = Element::new(kind, x + 50.0, y + 25.0);
        e.id = id.into();
        e.label = Some(label.into());
        e.w = 100.0;
        e.h = 50.0;
        e.x = x;
        e.y = y;
        e
    }

    fn unit_document() -> Document {
        let mut doc = Document::default();
        doc.elements
            .push(unit_element("a", "rect", 10.0, 10.0, "Total 42"));
        doc.elements
            .push(unit_element("b", "text", 10.0, 100.0, "Revenue 1,200"));
        doc
    }

    fn improve() -> Options {
        Options {
            layout: Layout::Improve,
            ..Options::default()
        }
    }

    fn unit_request(options: Options) -> UnitRequest {
        UnitRequest::new(
            unit_document(),
            [0.0, 0.0, 400.0, 300.0],
            options,
            Agent::Claude,
        )
    }

    fn source() -> UnitSource {
        let doc = Document {
            elements: vec![unit_element("a", "rect", 10.0, 10.0, "Total 42")],
            ..Document::default()
        };
        UnitSource {
            key: "u1".into(),
            ordinal: 1,
            label: "Slide 1".into(),
            region: [0.0, 0.0, 400.0, 300.0],
            document: doc,
            editable: BTreeSet::from(["a".to_owned()]),
            assets: BTreeSet::new(),
            reference: None,
        }
    }

    fn patch(upserts: Vec<Element>, deletes: &[&str]) -> Patch {
        Patch {
            base_revision: 0,
            operation_id: "op".into(),
            summary: "test".into(),
            delete_ids: deletes.iter().map(|s| (*s).to_owned()).collect(),
            upsert_elements: upserts,
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        }
    }

    fn move_a() -> Patch {
        patch(vec![unit_element("a", "rect", 30.0, 30.0, "Total 42")], &[])
    }

    fn finished(patch: Option<Patch>) -> Reply {
        Reply::Finished {
            patch,
            produced: BTreeSet::new(),
        }
    }

    #[derive(Default)]
    struct Log {
        starts: Vec<(u32, u32, Vec<String>)>,
        interrupts: Vec<String>,
        replies: HashMap<String, Reply>,
        reference_assets: Vec<Option<String>>,
        next: u32,
    }

    #[derive(Clone, Default)]
    struct Handle(Rc<RefCell<Log>>);

    impl Handle {
        fn reply(&self, session: &str, reply: Reply) {
            self.0
                .borrow_mut()
                .replies
                .insert(session.to_owned(), reply);
        }
        fn starts(&self) -> Vec<(u32, u32, Vec<String>)> {
            self.0.borrow().starts.clone()
        }
        fn interrupts(&self) -> Vec<String> {
            self.0.borrow().interrupts.clone()
        }
        fn reference_assets(&self) -> Vec<Option<String>> {
            self.0.borrow().reference_assets.clone()
        }
    }

    struct Fake(Handle);

    impl Provider for Fake {
        fn backend(&self) -> Backend {
            Backend {
                key: "fake".into(),
                concurrent: false,
            }
        }
        fn start(
            &mut self,
            packet: &Packet,
            attempt: u32,
            repair: &[String],
        ) -> Result<String, String> {
            let mut log = (self.0).0.borrow_mut();
            log.next += 1;
            log.starts.push((packet.ordinal, attempt, repair.to_vec()));
            log.reference_assets
                .push(packet.reference.as_ref().map(|r| r.asset().to_owned()));
            Ok(format!("s{}", log.next))
        }
        fn poll(&mut self, session: &str) -> Option<Reply> {
            (self.0).0.borrow_mut().replies.remove(session)
        }
        fn interrupt(&mut self, session: &str) {
            (self.0).0.borrow_mut().interrupts.push(session.to_owned());
        }
        fn set_paused(&mut self, _session: &str, _paused: bool) {}
    }

    fn run_with(handle: &Handle, request: UnitRequest) -> UnitRedraw {
        UnitRedraw::with_provider(Box::new(Fake(handle.clone())), request, Config::default())
            .unwrap()
    }

    fn png(colour: [u8; 4]) -> Vec<u8> {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba(colour))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn a_saved_style_reaches_the_unit_request_and_the_agent_prompt() {
        let options = Options {
            style: Some("ink".into()),
            ..Options::default()
        };
        let mut unit_source = source();
        unit_source.label = "Slide 1".into();
        let packet = build(&unit_source, &options, &[]).unwrap();
        assert!(
            packet.prompt.contains("crtalo.style('ink')"),
            "{}",
            packet.prompt
        );
        let dir = temp("style-request");
        let req = request_for(&packet, packet.prompt.clone(), dir.clone());
        assert_eq!(req.style.as_deref(), Some("ink"));
        let prompt = crate::ai::prompt_head(&req.text, req.style.as_deref());
        assert!(prompt.contains("crtalo.style('ink')"), "{prompt}");
        assert!(prompt.contains("Style: "), "{prompt}");
        let _ = fs::remove_dir_all(&dir);

        // A saved style slug called "clean" is still a saved style to read, not the built-in look.
        let saved_clean = Options {
            style: Some("clean".into()),
            ..Options::default()
        };
        let packet = build(&source(), &saved_clean, &[]).unwrap();
        assert!(
            packet.prompt.contains("crtalo.style('clean')"),
            "{}",
            packet.prompt
        );
        // The built-in Clean look is separate and must not send the agent to crtalo.style.
        let built_in = Options {
            look: Some("clean".into()),
            ..Options::default()
        };
        let packet = build(&source(), &built_in, &[]).unwrap();
        assert!(packet.prompt.contains("Style: Clean."), "{}", packet.prompt);
        assert!(!packet.prompt.contains("crtalo.style"), "{}", packet.prompt);
    }

    #[test]
    fn request_sees_only_the_unit_and_matches_unit_scope() {
        let packet = build(&source(), &Options::default(), &[]).unwrap();
        let dir = temp("req");
        let req = request_for(&packet, "redraw".into(), dir.clone());
        assert_eq!(req.region, Some([0.0, 0.0, 400.0, 300.0]));
        assert_eq!(req.selection, vec!["a".to_owned()]);
        assert_eq!(req.document.elements.len(), 1);
        assert_eq!(req.assets, Some(dir));
        assert_eq!(req.revision, 0);
        let scope = crate::canvas_api::editor_scope(&req.selection, &[], req.region);
        assert_eq!(
            scope,
            crate::doc_import::redraw::policy::unit_scope(&packet.editable, packet.region)
        );
        assert!(scope.may_edit("a"));
        assert!(!scope.may_edit("elsewhere"));
    }

    #[test]
    fn public_api_returns_verified_elements_and_issues() {
        let h = Handle::default();
        let mut run = run_with(&h, unit_request(improve()));
        let t0 = Instant::now();
        run.tick(t0);
        assert_eq!(h.starts().len(), 1);
        h.reply("s1", finished(Some(move_a())));
        run.tick(t0);
        let outcome = run.outcome().unwrap();
        assert_eq!(outcome.status, UnitStatus::Ai);
        assert!(outcome.accepted());
        assert!(outcome.issues.is_empty());
        assert!(outcome.fallback_reason.is_none());
        let a = outcome.elements.iter().find(|e| e.id == "a").unwrap();
        assert_eq!((a.x, a.y), (30.0, 30.0));
        let automatic_a = outcome
            .automatic
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert_eq!((automatic_a.x, automatic_a.y), (10.0, 10.0));
        assert!(outcome.patch.is_some());
    }

    #[test]
    fn public_api_repairs_once_then_falls_back_with_preserve_issues() {
        let h = Handle::default();
        let mut run = run_with(&h, unit_request(Options::default()));
        let t0 = Instant::now();
        run.tick(t0);
        let bad = || {
            finished(Some(patch(
                vec![unit_element("a", "rect", 10.0, 10.0, "Total 43")],
                &[],
            )))
        };
        h.reply("s1", bad());
        run.tick(t0);
        let starts = h.starts();
        assert_eq!(starts.len(), 2, "one repair is dispatched after rejection");
        assert_eq!((starts[1].0, starts[1].1), (1, 2));
        assert!(
            !starts[1].2.is_empty(),
            "repair quotes the rejected reasons"
        );
        h.reply("s2", bad());
        run.tick(t0);
        let outcome = run.outcome().unwrap();
        assert_eq!(outcome.status, UnitStatus::Rejected);
        assert!(!outcome.accepted());
        assert!(outcome.issues.iter().any(|i| i.code == "text"));
        assert_eq!(outcome.elements, outcome.automatic.elements);
        assert!(outcome.patch.is_none());
        assert!(
            outcome
                .fallback_reason
                .as_deref()
                .is_some_and(|r| !r.is_empty())
        );
    }

    #[test]
    fn public_api_rejects_out_of_bounds_and_unapproved_assets() {
        let t0 = Instant::now();
        let h = Handle::default();
        let mut run = run_with(&h, unit_request(improve()));
        run.tick(t0);
        let outside = || {
            finished(Some(patch(
                vec![unit_element("a", "rect", 500.0, 30.0, "Total 42")],
                &[],
            )))
        };
        h.reply("s1", outside());
        run.tick(t0);
        h.reply("s2", outside());
        run.tick(t0);
        let outcome = run.outcome().unwrap();
        assert_eq!(outcome.status, UnitStatus::Rejected);
        assert!(outcome.issues.iter().any(|i| i.code == "scope"));

        let h2 = Handle::default();
        let options = Options {
            layout: Layout::Improve,
            images: Images::Redraw,
            ..Options::default()
        };
        let mut run2 = run_with(&h2, unit_request(options));
        run2.tick(t0);
        let asset = "sha256-0000000000000000000000000000000000000000000000000000000000000000.png";
        let mut picture = unit_element("pic", "image", 10.0, 200.0, "");
        picture.label = None;
        picture.image = Some(ImageData {
            asset: asset.into(),
            natural: [2.0, 2.0],
            crop: None,
            redact: Vec::new(),
            obscure: Vec::new(),
            alt: None,
            source: None,
            spotlight: None,
            trace: None,
            colors: Vec::new(),
        });
        let bad_asset = || finished(Some(patch(vec![picture.clone()], &[])));
        h2.reply("s1", bad_asset());
        run2.tick(t0);
        h2.reply("s2", bad_asset());
        run2.tick(t0);
        let outcome2 = run2.outcome().unwrap();
        assert_eq!(outcome2.status, UnitStatus::Rejected);
        assert!(outcome2.issues.iter().any(|i| i.code == "asset"));
    }

    #[test]
    fn public_api_cancellation_interrupts_and_falls_back_to_automatic() {
        let h = Handle::default();
        let mut run = run_with(&h, unit_request(improve()));
        let t0 = Instant::now();
        run.tick(t0);
        assert_eq!(
            run.status(),
            Some(Status::Running {
                attempt: 1,
                repair: false
            })
        );
        run.cancel();
        assert_eq!(h.interrupts(), vec!["s1".to_owned()]);
        let outcome = run.outcome().unwrap();
        assert_eq!(outcome.status, UnitStatus::Cancelled);
        assert_eq!(outcome.elements, outcome.automatic.elements);
        assert!(outcome.issues.is_empty());
        assert_eq!(outcome.fallback_reason.as_deref(), Some("Cancelled"));
        // A late answer after cancellation cannot land.
        h.reply("s1", finished(Some(move_a())));
        run.tick(t0);
        assert_eq!(run.outcome().unwrap().status, UnitStatus::Cancelled);
    }

    #[test]
    fn run_stops_on_cancel_token_and_completes_with_a_fake_provider() {
        let h = Handle::default();
        let token = CancelToken::new();
        token.cancel();
        let outcome = run_with(&h, unit_request(improve()))
            .run(Some(&token))
            .unwrap();
        assert_eq!(outcome.status, UnitStatus::Cancelled);
        assert!(h.starts().is_empty());
        assert_eq!(outcome.elements, outcome.automatic.elements);

        let h2 = Handle::default();
        h2.reply("s1", finished(Some(move_a())));
        let outcome2 = run_with(&h2, unit_request(improve())).run(None).unwrap();
        assert_eq!(outcome2.status, UnitStatus::Ai);
        assert_eq!(h2.starts().len(), 1);
    }

    #[test]
    fn public_api_timeout_and_agent_failure_fall_back_to_automatic() {
        let h = Handle::default();
        let t0 = Instant::now();
        let mut run = run_with(&h, unit_request(improve()));
        run.tick(t0);
        run.tick(t0 + ATTEMPT_DEADLINE);
        let outcome = run.outcome().unwrap();
        assert_eq!(outcome.status, UnitStatus::TimedOut);
        assert_eq!(outcome.elements, outcome.automatic.elements);
        assert_eq!(h.interrupts(), vec!["s1".to_owned()]);
        assert_eq!(run.status(), Some(Status::TimedOut));

        let h2 = Handle::default();
        let mut run2 = run_with(&h2, unit_request(improve()));
        run2.tick(t0);
        h2.reply("s1", Reply::Failed("agent missing".into()));
        run2.tick(t0);
        let outcome2 = run2.outcome().unwrap();
        assert_eq!(outcome2.status, UnitStatus::Failed("agent missing".into()));
        assert_eq!(outcome2.elements, outcome2.automatic.elements);
        assert!(
            outcome2
                .fallback_reason
                .as_deref()
                .is_some_and(|r| r.contains("agent missing"))
        );
    }

    #[test]
    fn reference_image_is_carried_into_the_packet_and_not_allowlisted() {
        let bytes = png([0, 255, 0, 255]);
        let reference = ReferenceImage::from_bytes(bytes.clone()).unwrap();
        assert!(reference.asset().ends_with(".png"));
        assert_eq!(reference.bytes(), bytes.as_slice());
        assert!(ReferenceImage::from_bytes(b"not an image".to_vec()).is_err());

        let base = build(&source(), &Options::default(), &[]).unwrap();
        let mut with_ref = source();
        with_ref.reference = Some(reference.clone());
        let packet = build(&with_ref, &Options::default(), &[]).unwrap();
        assert_ne!(base.digest, packet.digest);
        assert!(packet.prompt.contains(reference.asset()));
        assert!(packet.prompt.contains("\"reference_image\""));
        assert!(!packet.assets.contains(reference.asset()));

        let h = Handle::default();
        let mut run = run_with(
            &h,
            unit_request(improve()).with_reference(reference.clone()),
        );
        run.tick(Instant::now());
        assert_eq!(
            h.reference_assets(),
            vec![Some(reference.asset().to_owned())]
        );
        run.cancel();

        let path = temp("ref.png");
        fs::write(&path, &bytes).unwrap();
        let from_path = ReferenceImage::from_path(&path).unwrap();
        assert_eq!(from_path, reference);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn provider_stages_approved_assets_and_reference_privately() {
        let work = temp("stage-run");
        let approved = png([255, 0, 0, 255]);
        let name = format!("sha256-{}.png", hex(&Sha256::digest(&approved)));
        let input = work.join("in").join(&name);
        render::private_directory(&work.join("in")).unwrap();
        render::write_private(&input, &approved).unwrap();
        assert_eq!(stage_asset(&work, &input).unwrap(), name);

        let reference = ReferenceImage::from_bytes(png([0, 0, 255, 255])).unwrap();
        let mut src = source();
        src.assets = BTreeSet::from([name.clone()]);
        src.reference = Some(reference.clone());
        let packet = build(&src, &Options::default(), &[]).unwrap();
        let dir = work.join("run");
        stage_run_files(&work, &packet, &dir).unwrap();
        assert_eq!(fs::read(dir.join(&name)).unwrap(), approved);
        assert_eq!(
            fs::read(dir.join(reference.asset())).unwrap(),
            reference.bytes()
        );
        assert!(!dir.join("not-approved.png").exists());

        let mut missing = source();
        missing.assets = BTreeSet::from([
            "sha256-1111111111111111111111111111111111111111111111111111111111111111.png"
                .to_owned(),
        ]);
        let missing_packet = build(&missing, &Options::default(), &[]).unwrap();
        assert!(stage_run_files(&work, &missing_packet, &work.join("run2")).is_err());
        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn provider_for_agent_overrides_the_run_without_changing_the_client() {
        let client = Client::dummy_for_test();
        assert_eq!(client.settings.agent, Agent::OpenCode);
        let work = temp("agent");
        let provider =
            UnitProvider::for_agent(client.clone(), work.clone(), Agent::Claude).unwrap();
        assert_eq!(provider.backend().key, "claude");
        assert_eq!(client.settings.agent, Agent::OpenCode);
        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn unit_request_builders_and_validation() {
        let mut doc = unit_document();
        let mut hidden = unit_element("h", "rect", 20.0, 20.0, "secret");
        hidden.hidden = true;
        doc.elements.push(hidden);
        let request = UnitRequest::new(
            doc.clone(),
            [0.0, 0.0, 400.0, 300.0],
            Options::default(),
            Agent::Claude,
        )
        .with_model("provider/model")
        .with_instructions("Make it calm")
        .with_editable(["a"])
        .with_assets(["sha256-x.png"]);
        assert_eq!(request.ordinal, 1);
        assert_eq!(request.editable, BTreeSet::from(["a".to_owned()]));
        assert_eq!(request.options.model, "provider/model");
        assert_eq!(request.options.instructions, "Make it calm");
        assert_eq!(request.assets, BTreeSet::from(["sha256-x.png".to_owned()]));

        let defaults = UnitRequest::new(
            doc,
            [0.0, 0.0, 400.0, 300.0],
            Options::default(),
            Agent::Claude,
        );
        assert!(defaults.editable.contains("a"));
        assert!(defaults.editable.contains("b"));
        assert!(!defaults.editable.contains("h"));

        let long = Options {
            instructions: "x".repeat(8_001),
            ..Options::default()
        };
        let too_long = UnitRequest::new(
            unit_document(),
            [0.0, 0.0, 400.0, 300.0],
            long,
            Agent::Claude,
        );
        let h = Handle::default();
        assert!(UnitRedraw::with_provider(Box::new(Fake(h)), too_long, Config::default()).is_err());
    }

    #[test]
    fn stage_asset_accepts_matching_hash_and_rejects_mismatch() {
        let work = temp("stage");
        let bytes = png([255, 0, 0, 255]);
        let name = format!("sha256-{}.png", hex(&Sha256::digest(&bytes)));
        let file = work.join("in").join(&name);
        render::private_directory(&work.join("in")).unwrap();
        render::write_private(&file, &bytes).unwrap();
        assert_eq!(stage_asset(&work, &file).unwrap(), name);
        assert!(work.join("assets").join(&name).exists());
        // Same name again with the same bytes is fine; different bytes are refused.
        assert_eq!(stage_asset(&work, &file).unwrap(), name);

        let bad = work
            .join("in")
            .join(format!("sha256-{}.png", hex(&[0u8; 32])));
        render::write_private(&bad, &bytes).unwrap();
        assert!(stage_asset(&work, &bad).is_err());
        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn stage_asset_refuses_unknown_extension() {
        let work = temp("ext");
        let file = work.join(format!("sha256-{}.exe", hex(&[1u8; 32])));
        render::private_directory(&work).unwrap();
        render::write_private(&file, b"MZ").unwrap();
        assert!(stage_asset(&work, &file).is_err());
        let _ = fs::remove_dir_all(&work);
    }
}
