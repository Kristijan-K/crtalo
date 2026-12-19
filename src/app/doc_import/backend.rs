//! The real Smart Import backend bridge.
//!
//! The window talks to [`ImportBackend`]; this module adapts that port to the shared pure format
//! service in `crate::doc_import::formats`. That service probes and converts PPTX, PDF and XLSX
//! files without touching the drawing or any service handle. This bridge snapshots the source
//! once, stages assets in a private folder, remaps element IDs to fresh globally unique values,
//! and (for AI redraw) runs one isolated unit through [`ai::import::UnitRedraw`]. Only
//! `publish.rs` installs staged assets into the drawing and commits, on Apply.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(test)]
use super::bridge::PdfMode;
use super::bridge::{
    Additions, Cancel, ContentChoice, ConvertOptions, Fault as BridgeFault, ImageChoice,
    ImportBackend, Issue, LayoutChoice, Mode, Probe, RedrawOptions, RenderedReference, Severity,
    SourceFormat, SourceToken, StagedAsset, StyleChoice, UNAVAILABLE_REASON, UnitInfo, UnitKind,
};
use crate::agents::Agent;
use crate::ai;
use crate::assets;
use crate::doc_import::formats::{self, ConvertedUnit, FormatError, InputFormat};
use crate::doc_import::plan::ids::IdAllocator;
#[cfg(test)]
use crate::doc_import::render_host::HelperCommand;
use crate::doc_import::render_host::{Fault as RenderFault, RenderHost, RenderRequest, Target};
use crate::doc_import::types::{Format, Severity as CoreSeverity, UnitKey};
use crate::scene::{Author, Document, Element};

/// Largest source file admitted by the window bridge, in bytes (§4.2).
pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// Whether a format reader is compiled into this build.
pub fn formats_available() -> bool {
    !formats::available_formats().is_empty()
}

/// A strategy for running one isolated AI redraw. Production uses the configured agent client;
/// tests inject a fake provider to prove accepted and fallback paths without a live agent.
pub trait RedrawDriver: Send + Sync {
    fn available(&self) -> bool;
    fn available_agent(&self) -> Agent {
        Agent::OpenCode
    }
    fn run(
        &self,
        request: ai::import::UnitRequest,
        work: &Path,
        cancel: &Cancel,
    ) -> Result<ai::import::UnitOutcome, String>;
}

struct AiState {
    settings: ai::Settings,
    client: Option<ai::Client>,
}

struct LiveRedraw {
    state: Mutex<AiState>,
}

impl LiveRedraw {
    fn new(settings: ai::Settings, client: Option<ai::Client>) -> Self {
        Self {
            state: Mutex::new(AiState { settings, client }),
        }
    }

    fn update(&self, settings: ai::Settings, client: Option<ai::Client>) {
        if let Ok(mut state) = self.state.lock() {
            state.settings = settings;
            state.client = client;
        }
    }

    fn configured(state: &AiState) -> bool {
        if state.client.is_none() {
            return false;
        }
        match state.settings.agent {
            Agent::OpenCode => {
                !state.settings.server.trim().is_empty()
                    || state.settings.model_ref().ok().flatten().is_some()
            }
            agent => !state.settings.agent_model.trim().is_empty() || agent.on_path(),
        }
    }
}

impl RedrawDriver for LiveRedraw {
    fn available(&self) -> bool {
        self.state
            .lock()
            .map(|state| Self::configured(&state))
            .unwrap_or(false)
    }

    fn available_agent(&self) -> Agent {
        self.state
            .lock()
            .map(|state| state.settings.agent)
            .unwrap_or(Agent::OpenCode)
    }

    fn run(
        &self,
        request: ai::import::UnitRequest,
        work: &Path,
        cancel: &Cancel,
    ) -> Result<ai::import::UnitOutcome, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "The AI settings are unavailable".to_string())?;
        if !Self::configured(&state) {
            return Err("AI redraw is not available: set up an agent in Settings".into());
        }
        let client = state
            .client
            .as_ref()
            .ok_or_else(|| "AI redraw is not available: set up an agent in Settings".to_string())?;
        let config = crate::doc_import::redraw::Config {
            max_active: 1,
            deadline: crate::doc_import::redraw::ATTEMPT_DEADLINE,
            repairs: 1,
        };
        let mut redraw = ai::import::UnitRedraw::from_client(client, work, request, config)?;
        loop {
            if cancel.is_cancelled() && !redraw.is_settled() {
                let _ = redraw.cancel();
            }
            if !redraw.is_settled() {
                let _ = redraw.tick(Instant::now());
            }
            if redraw.is_settled() {
                return redraw.outcome();
            }
            if cancel.is_cancelled() {
                let _ = redraw.cancel();
                let _ = redraw.tick(Instant::now());
                if redraw.is_settled() {
                    return redraw.outcome();
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[allow(dead_code)] // The injected-driver variant is used by tests.
enum RedrawMode {
    Live(LiveRedraw),
    Driver(Arc<dyn RedrawDriver>),
}

/// Longest edge of a review reference render, in pixels (design §4.2: 1,600 px references).
const REFERENCE_LONG_EDGE_PX: u32 = 1_600;
/// Deadline for one reference page render.
const REFERENCE_DEADLINE: Duration = Duration::from_secs(30);

/// One independently rendered reference image of a source unit.
#[derive(Clone, Debug)]
pub struct ReferenceRaster {
    pub png: Vec<u8>,
    pub pixels: [u32; 2],
    pub renderer: String,
}

/// Strategy for rendering a source unit independently of its conversion. Production uses the
/// isolated Poppler render host; tests inject a fake or a test-configured host.
pub trait ReferenceDriver: Send + Sync {
    fn render_pdf(
        &self,
        input: &Path,
        page: u32,
        unit: &str,
        work_root: &Path,
        cancel: &Cancel,
    ) -> Result<ReferenceRaster, BridgeFault>;
}

/// The isolated Poppler renderer used by the app: the helper process is killable and every
/// Poppler child runs inside the Linux sandbox (see `doc_import::render_host`).
#[derive(Default)]
pub struct LiveReference {
    #[cfg(test)]
    helper: Option<HelperCommand>,
}

impl LiveReference {
    #[cfg(test)]
    pub(crate) fn with_helper(helper: HelperCommand) -> Self {
        Self {
            helper: Some(helper),
        }
    }

    fn helper_command(&self) -> std::io::Result<crate::doc_import::render_host::HelperCommand> {
        #[cfg(test)]
        if let Some(helper) = &self.helper {
            return Ok(helper.clone());
        }
        crate::doc_import::render_host::binary_helper_command()
    }
}

impl ReferenceDriver for LiveReference {
    fn render_pdf(
        &self,
        input: &Path,
        page: u32,
        unit: &str,
        work_root: &Path,
        cancel: &Cancel,
    ) -> Result<ReferenceRaster, BridgeFault> {
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let command = self.helper_command().map_err(|e| {
            BridgeFault::Failed(format!("Cannot start the PDF reference renderer: {e}"))
        })?;
        crate::canvas_api::render::private_directory(work_root).map_err(|e| {
            BridgeFault::Failed(format!("Cannot create the PDF reference folder: {e}"))
        })?;
        let host = RenderHost::new(command, work_root.to_path_buf());
        let request = RenderRequest {
            unit,
            input,
            page,
            target: Target::Reference,
            long_edge_px: REFERENCE_LONG_EDGE_PX,
            clip: None,
            transparent: false,
            deadline: REFERENCE_DEADLINE,
        };
        let rendered = host
            .render(&request, Some(cancel.flag()))
            .map_err(reference_fault)?;
        Ok(ReferenceRaster {
            png: rendered.png,
            pixels: [rendered.width_px, rendered.height_px],
            renderer: rendered.renderer,
        })
    }
}

fn reference_fault(fault: RenderFault) -> BridgeFault {
    match fault {
        RenderFault::Unavailable { reason } => {
            BridgeFault::Unavailable(format!("PDF original not rendered: {reason}"))
        }
        RenderFault::Cancelled => BridgeFault::Cancelled,
        RenderFault::Timeout => BridgeFault::Failed("PDF original render timed out".into()),
        RenderFault::Crashed { detail } => {
            BridgeFault::Failed(format!("PDF original render failed: {detail}"))
        }
        RenderFault::Malformed { detail }
        | RenderFault::TooLarge { detail }
        | RenderFault::Io { detail } => {
            BridgeFault::Failed(format!("PDF original render failed: {detail}"))
        }
        RenderFault::Rejected { message, .. } => {
            BridgeFault::Failed(format!("PDF original render was refused: {message}"))
        }
    }
}

/// A reference driver that reports unavailability, used by tests that do not exercise rendering.
#[cfg(test)]
struct UnavailableReference;

#[cfg(test)]
impl ReferenceDriver for UnavailableReference {
    fn render_pdf(
        &self,
        _input: &Path,
        _page: u32,
        _unit: &str,
        _work_root: &Path,
        _cancel: &Cancel,
    ) -> Result<ReferenceRaster, BridgeFault> {
        Err(BridgeFault::Unavailable(
            "Original not rendered: no test reference renderer is configured".into(),
        ))
    }
}

/// The real backend: private source snapshots and the shared format converters.
pub struct RealBackend {
    root: PathBuf,
    seed: [u8; 16],
    next: AtomicU64,
    sources: Mutex<HashMap<u64, Arc<Source>>>,
    redraw: RedrawMode,
    reference: Arc<dyn ReferenceDriver>,
}

impl Default for RealBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl RealBackend {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "crtalo-import-stage-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let mut seed = [0u8; 16];
        seed.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..16]);
        Self {
            root,
            seed,
            next: AtomicU64::new(0),
            sources: Mutex::new(HashMap::new()),
            redraw: RedrawMode::Live(LiveRedraw::new(ai::Settings::default(), None)),
            reference: Arc::new(LiveReference::default()),
        }
    }

    #[cfg(test)]
    pub(crate) fn at(root: PathBuf) -> Self {
        let mut backend = Self::new();
        backend.root = root;
        backend.reference = Arc::new(UnavailableReference);
        backend
    }

    #[cfg(test)]
    pub(crate) fn at_with_reference_driver(
        root: PathBuf,
        reference: Arc<dyn ReferenceDriver>,
    ) -> Self {
        let mut backend = Self::at(root);
        backend.reference = reference;
        backend
    }

    #[cfg(test)]
    pub(crate) fn at_root_with_driver(root: PathBuf, driver: Arc<dyn RedrawDriver>) -> Self {
        let mut backend = Self::at(root);
        backend.redraw = RedrawMode::Driver(driver);
        backend
    }

    #[cfg(test)]
    pub(crate) fn at_root_with_drivers(
        root: PathBuf,
        driver: Arc<dyn RedrawDriver>,
        reference: Arc<dyn ReferenceDriver>,
    ) -> Self {
        let mut backend = Self::at_root_with_driver(root, driver);
        backend.reference = reference;
        backend
    }

    /// Updates the configured agent client/settings used by AI redraw.
    pub fn refresh_ai(&self, settings: ai::Settings, client: Option<ai::Client>) {
        if let RedrawMode::Live(live) = &self.redraw {
            live.update(settings, client);
        }
    }

    fn lock_sources(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, HashMap<u64, Arc<Source>>>, BridgeFault> {
        self.sources
            .lock()
            .map_err(|_| BridgeFault::Failed("The import stage is unavailable".into()))
    }

    fn redraw_driver(&self) -> &dyn RedrawDriver {
        match &self.redraw {
            RedrawMode::Live(live) => live,
            RedrawMode::Driver(driver) => driver.as_ref(),
        }
    }

    fn redraw_available_now(&self) -> bool {
        self.redraw_driver().available()
    }
}

impl Drop for RealBackend {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.root).is_ok_and(|m| m.is_dir()) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

/// One snapshotted source, owned by a [`SourceToken`]. Its asset stage is private and removed
/// when the last worker holding it finishes and the window discards the source.
struct Source {
    token: u64,
    format: InputFormat,
    bytes: Arc<[u8]>,
    units: Vec<formats::ProbeUnit>,
    stage: Arc<Stage>,
    /// Private copy of the source PDF used as renderer input, written at most once.
    pdf_input: Mutex<Option<PathBuf>>,
    /// Rendering capability failure remembered for this source, so remaining units fail fast.
    reference_unavailable: Mutex<Option<String>>,
    /// Approved reference PNG bytes already rendered for a unit, keyed by unit key.
    references: Mutex<HashMap<String, Vec<u8>>>,
}

/// A private directory for one source's content-addressed staged assets.
struct Stage {
    dir: PathBuf,
}

impl Drop for Stage {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.dir).is_ok_and(|m| m.is_dir()) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

impl Stage {
    fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn ensure_dir(&self) -> Result<(), BridgeFault> {
        if fs::symlink_metadata(&self.dir).is_ok_and(|m| m.is_dir()) {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)
            .map_err(|e| BridgeFault::Failed(format!("cannot create the import stage: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }

    fn assets(&self) -> Result<assets::Assets, BridgeFault> {
        self.ensure_dir()?;
        Ok(assets::Assets::at(self.dir.clone()))
    }

    fn path_for(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Turns the format service's asset references into staged file paths, checking that each
    /// content-addressed file exists and is a regular file.
    fn staged_assets(
        &self,
        refs: &[formats::ConvertedAssetRef],
    ) -> Result<Vec<StagedAsset>, BridgeFault> {
        let mut out = Vec::new();
        for asset in refs {
            if !crate::scene::valid_asset(&asset.name) {
                return Err(BridgeFault::Failed(
                    "The import produced an unsafe image name".into(),
                ));
            }
            let path = self.path_for(&asset.name);
            let meta = fs::symlink_metadata(&path)
                .map_err(|_| BridgeFault::Failed("A staged image is missing".into()))?;
            if !meta.is_file() {
                return Err(BridgeFault::Failed(
                    "A staged image is not a regular file".into(),
                ));
            }
            if !out
                .iter()
                .any(|staged: &StagedAsset| staged.name == asset.name)
            {
                out.push(StagedAsset {
                    name: asset.name.clone(),
                    path,
                });
            }
        }
        Ok(out)
    }

    fn stage_verified_bytes(&self, name: &str, bytes: &[u8]) -> Result<StagedAsset, BridgeFault> {
        if !crate::scene::valid_asset(name) {
            return Err(BridgeFault::Failed("An AI image has an unsafe name".into()));
        }
        let (extension, _) = assets::sniff(bytes)
            .map_err(|error| BridgeFault::Failed(format!("An AI image is invalid: {error}")))?;
        if assets::name_for(bytes, extension) != name {
            return Err(BridgeFault::Failed(
                "An AI image does not match its content name".into(),
            ));
        }
        self.ensure_dir()?;
        let path = self.path_for(name);
        write_private_file(&path, bytes).map_err(BridgeFault::Failed)?;
        Ok(StagedAsset {
            name: name.to_owned(),
            path,
        })
    }
}

/// Writes a private file (mode 0600 on Unix) under a checked content-addressed name, leaving an
/// identical existing file alone and refusing one with different content.
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create the stage: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
    }
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.is_file() || meta.len() != bytes.len() as u64 {
            return Err("a staged image conflicts with its name".into());
        }
        let existing = fs::read(path).map_err(|e| e.to_string())?;
        if existing == bytes {
            return Ok(());
        }
        return Err("a staged image conflicts with its content name".into());
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !crate::scene::valid_asset(&name) {
        return Err("unsafe staged asset name".into());
    }
    let parent = path
        .parent()
        .ok_or_else(|| "the stage has no directory".to_string())?;
    let temp = parent.join(format!(".crtalo-{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temp)
        .map_err(|e| format!("cannot write the stage: {e}"))?;
    let result = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("cannot write the stage: {e}"));
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    fs::rename(&temp, path).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("cannot keep the staged image: {e}")
    })
}

/// Reads a user-chosen file once into memory: regular files only, links refused, size bounded,
/// cancellation checked while reading.
fn read_source(path: &Path, cancel: &Cancel) -> Result<(Vec<u8>, String), BridgeFault> {
    if cancel.is_cancelled() {
        return Err(BridgeFault::Cancelled);
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|_| BridgeFault::Failed("The file cannot be read".into()))?;
    if !meta.is_file() {
        return Err(BridgeFault::Failed(
            "Choose a regular file to import".into(),
        ));
    }
    if meta.len() > MAX_SOURCE_BYTES {
        return Err(BridgeFault::Failed(
            "The file is larger than 64 MiB; split it before importing".into(),
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    let mut file = options
        .open(path)
        .map_err(|_| BridgeFault::Failed("The file cannot be read".into()))?;
    let meta = file
        .metadata()
        .map_err(|_| BridgeFault::Failed("The file cannot be read".into()))?;
    if !meta.is_file() {
        return Err(BridgeFault::Failed(
            "Choose a regular file to import".into(),
        ));
    }
    if meta.len() > MAX_SOURCE_BYTES {
        return Err(BridgeFault::Failed(
            "The file is larger than 64 MiB; split it before importing".into(),
        ));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into());
    let mut bytes = Vec::with_capacity(meta.len().min(1024 * 1024) as usize);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let read = file
            .read(&mut chunk)
            .map_err(|e| BridgeFault::Failed(format!("The file cannot be read: {e}")))?;
        if read == 0 {
            break;
        }
        if (bytes.len() + read) as u64 > MAX_SOURCE_BYTES {
            return Err(BridgeFault::Failed(
                "The file is larger than 64 MiB; split it before importing".into(),
            ));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Ok((bytes, name))
}

fn format_fault(error: FormatError) -> BridgeFault {
    match error {
        FormatError::Cancelled => BridgeFault::Cancelled,
        FormatError::Unavailable(message) => BridgeFault::Unavailable(message),
        FormatError::Unsupported(message)
        | FormatError::Malformed(message)
        | FormatError::Failed(message) => BridgeFault::Failed(message),
    }
}

impl RealBackend {
    fn probe_loaded(
        &self,
        name: String,
        format: InputFormat,
        bytes: Vec<u8>,
        cancel: &Cancel,
    ) -> Result<Probe, BridgeFault> {
        let probed =
            formats::probe(&bytes, format, &|| cancel.is_cancelled()).map_err(format_fault)?;
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let size = bytes.len() as u64;
        let token = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let stage = Arc::new(Stage::new(self.root.join(format!("source-{token}"))));
        stage.ensure_dir()?;
        let source = Arc::new(Source {
            token,
            format,
            bytes: Arc::from(bytes),
            units: probed.units.clone(),
            stage,
            pdf_input: Mutex::new(None),
            reference_unavailable: Mutex::new(None),
            references: Mutex::new(HashMap::new()),
        });
        let units = probed
            .units
            .into_iter()
            .map(|unit| UnitInfo {
                key: unit.key,
                ordinal: unit.ordinal,
                kind: to_bridge_kind(unit.kind),
                label: unit.label,
                hidden: unit.hidden,
                size_pt: unit.size_pt.map(|[w, h]| [w as f32, h as f32]),
                objects: unit.objects,
            })
            .collect();
        let issues = probed.issues.iter().map(to_bridge_issue).collect();
        self.lock_sources()?.insert(token, source);
        Ok(Probe {
            source: SourceToken(token),
            name,
            format: to_bridge_format(format),
            bytes: size,
            units,
            issues,
        })
    }
}

impl ImportBackend for RealBackend {
    fn available(&self) -> bool {
        formats_available()
    }

    fn redraw_available(&self) -> bool {
        self.redraw_available_now()
    }

    fn probe(&self, path: &Path, cancel: &Cancel) -> Result<Probe, BridgeFault> {
        if !self.available() {
            return Err(BridgeFault::Unavailable(UNAVAILABLE_REASON.into()));
        }
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let (bytes, name) = read_source(path, cancel)?;
        let format = formats::detect_format(path, &bytes).map_err(format_fault)?;
        self.probe_loaded(name, format, bytes, cancel)
    }

    fn probe_bytes(
        &self,
        name: &str,
        format: SourceFormat,
        bytes: Vec<u8>,
        cancel: &Cancel,
    ) -> Result<Probe, BridgeFault> {
        if !self.available() {
            return Err(BridgeFault::Unavailable(UNAVAILABLE_REASON.into()));
        }
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        if bytes.len() as u64 > MAX_SOURCE_BYTES {
            return Err(BridgeFault::Failed(
                "The file is larger than 64 MiB; split it before importing".into(),
            ));
        }
        let display_name = if name.trim().is_empty() {
            "document".to_owned()
        } else {
            name.to_owned()
        };
        self.probe_loaded(display_name, from_bridge_format(format), bytes, cancel)
    }

    fn convert(
        &self,
        source: SourceToken,
        unit: &str,
        mode: Mode,
        options: ConvertOptions,
        redraw: Option<&RedrawOptions>,
        cancel: &Cancel,
    ) -> Result<Additions, BridgeFault> {
        if !self.available() {
            return Err(BridgeFault::Unavailable(UNAVAILABLE_REASON.into()));
        }
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let source = self
            .lock_sources()?
            .get(&source.0)
            .cloned()
            .ok_or_else(|| BridgeFault::Failed("The import source is no longer open".into()))?;
        let unit_info = source
            .units
            .iter()
            .find(|u| u.key == unit)
            .cloned()
            .ok_or_else(|| BridgeFault::Failed("That unit is not in this document".into()))?;
        source.stage.ensure_dir()?;
        let assets = source.stage.assets()?;
        let convert_opts = formats::UnitConvertOptions {
            notes: options.notes,
            include_hidden: unit_info.hidden,
            scene_order: unit_info.ordinal.max(1),
        };
        let converted = formats::convert_unit_with_pdf_mode(
            &source.bytes,
            source.format,
            unit_info.ordinal,
            &convert_opts,
            options.pdf_mode,
            &assets,
            &source.stage.dir,
            &|| cancel.is_cancelled(),
        )
        .map_err(format_fault)?;
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let automatic = self.additions_from_converted(
            &source,
            &unit_info.key,
            &converted,
            options.scenes,
            cancel,
        )?;
        if mode == Mode::Automatic {
            return Ok(automatic);
        }
        let redraw = redraw.ok_or_else(|| {
            BridgeFault::Failed("No AI redraw options were given for this unit".into())
        })?;
        let result = self.redraw_unit(&source, &unit_info, &converted, options, redraw, cancel);
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        result
    }

    fn reference(
        &self,
        source: SourceToken,
        unit: &str,
        cancel: &Cancel,
    ) -> Result<RenderedReference, BridgeFault> {
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let source = self
            .lock_sources()?
            .get(&source.0)
            .cloned()
            .ok_or_else(|| BridgeFault::Failed("The import source is no longer open".into()))?;
        let unit_info = source
            .units
            .iter()
            .find(|u| u.key == unit)
            .cloned()
            .ok_or_else(|| BridgeFault::Failed("That unit is not in this document".into()))?;
        self.render_reference(&source, &unit_info, cancel)
    }

    fn discard(&self, source: SourceToken) {
        if let Ok(mut sources) = self.sources.lock() {
            let _ = sources.remove(&source.0);
        }
    }

    fn refresh_ai(&self, settings: ai::Settings, client: Option<ai::Client>) {
        RealBackend::refresh_ai(self, settings, client);
    }
}

impl RealBackend {
    /// Renders one unit independently of conversion. Only PDF pages have a safe local reference
    /// renderer in this build; every other format reports that honestly.
    fn render_reference(
        &self,
        source: &Source,
        unit_info: &formats::ProbeUnit,
        cancel: &Cancel,
    ) -> Result<RenderedReference, BridgeFault> {
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let InputFormat::Core(Format::Pdf) = source.format else {
            return Err(BridgeFault::Unavailable(format!(
                "Original not rendered: no safe local reference renderer for {} in this build",
                source.format.label()
            )));
        };
        if let Some(reason) = source
            .reference_unavailable
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
        {
            return Err(BridgeFault::Unavailable(reason));
        }
        source.stage.ensure_dir()?;
        let input = {
            let mut slot = source
                .pdf_input
                .lock()
                .map_err(|_| BridgeFault::Failed("The PDF render input is unavailable".into()))?;
            if let Some(path) = slot.clone() {
                path
            } else {
                let path = source.stage.dir.join("reference-source.pdf");
                crate::canvas_api::render::replace_private(&path, &source.bytes).map_err(|e| {
                    BridgeFault::Failed(format!("Cannot stage the PDF for rendering: {e}"))
                })?;
                *slot = Some(path.clone());
                path
            }
        };
        let work_root = source.stage.dir.join("reference-render");
        let raster = match self.reference.render_pdf(
            &input,
            unit_info.ordinal,
            &unit_info.key,
            &work_root,
            cancel,
        ) {
            Ok(raster) => raster,
            Err(BridgeFault::Unavailable(reason)) => {
                if let Ok(mut slot) = source.reference_unavailable.lock() {
                    *slot = Some(reason.clone());
                }
                return Err(BridgeFault::Unavailable(reason));
            }
            Err(error) => return Err(error),
        };
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let assets = source.stage.assets()?;
        let added = assets.add_bytes(&raster.png).map_err(|e| {
            BridgeFault::Failed(format!("The PDF original image could not be staged: {e}"))
        })?;
        if !crate::scene::valid_asset(&added.name) {
            return Err(BridgeFault::Failed(
                "The PDF original image has an unsafe name".into(),
            ));
        }
        let path = source.stage.path_for(&added.name);
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| BridgeFault::Failed("The staged PDF original image is missing".into()))?;
        if !meta.is_file() {
            return Err(BridgeFault::Failed(
                "The staged PDF original image is not a regular file".into(),
            ));
        }
        if let Ok(mut cache) = source.references.lock() {
            cache.insert(unit_info.key.clone(), raster.png);
        }
        Ok(RenderedReference {
            asset: StagedAsset {
                name: added.name,
                path,
            },
            pixels: raster.pixels,
            renderer: raster.renderer,
        })
    }

    /// Reference bytes for an AI redraw's comparison channel, when a real reference was rendered.
    /// Rendering failures leave the redraw without a reference; the automatic result is unchanged.
    fn reference_bytes_for_redraw(
        &self,
        source: &Source,
        unit_info: &formats::ProbeUnit,
        cancel: &Cancel,
    ) -> Option<Vec<u8>> {
        if let Some(bytes) = source
            .references
            .lock()
            .ok()
            .and_then(|cache| cache.get(&unit_info.key).cloned())
        {
            return Some(bytes);
        }
        self.render_reference(source, unit_info, cancel).ok()?;
        source
            .references
            .lock()
            .ok()
            .and_then(|cache| cache.get(&unit_info.key).cloned())
    }

    fn additions_from_converted(
        &self,
        source: &Source,
        unit_key: &str,
        converted: &ConvertedUnit,
        scenes: bool,
        cancel: &Cancel,
    ) -> Result<Additions, BridgeFault> {
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let mut elements = converted.elements.clone();
        if scenes && let Some(scene) = &converted.scene {
            elements.push(scene.clone());
        }
        let elements = remap_elements(&self.seed, source.token, unit_key, elements)?;
        let assets = source.stage.staged_assets(&converted.assets)?;
        let mut issues: Vec<Issue> = converted.issues.iter().map(to_bridge_issue).collect();
        if elements.len() > 200 || assets.len() > 64 {
            issues.push(Issue {
                code: "high_unit_complexity".into(),
                severity: Severity::Warn,
                unit: Some(unit_key.to_owned()),
                count: elements.len().max(assets.len()) as u32,
                detail: format!(
                    "this unit produced {} elements and {} images; consider Page images mode or narrowing the page range",
                    elements.len(),
                    assets.len()
                ),
            });
        }
        Ok(Additions {
            unit: unit_key.to_owned(),
            elements,
            assets,
            issues,
        })
    }

    fn redraw_unit(
        &self,
        source: &Source,
        unit_info: &formats::ProbeUnit,
        converted: &ConvertedUnit,
        options: ConvertOptions,
        redraw: &RedrawOptions,
        cancel: &Cancel,
    ) -> Result<Additions, BridgeFault> {
        if converted.elements.is_empty() {
            return Err(BridgeFault::Failed(
                "There is nothing on this unit for AI to redraw".into(),
            ));
        }
        let driver = self.redraw_driver();
        if !driver.available() {
            return Err(BridgeFault::Failed(
                "AI redraw is not available: set up an agent in Settings".into(),
            ));
        }
        let mut doc = Document::default();
        doc.elements = converted.elements.clone();
        doc.meta.title = converted.label.clone();
        if let Err(error) = doc.validate() {
            return Err(BridgeFault::Failed(format!(
                "The automatic result cannot be redrawn: {error}"
            )));
        }
        let region = unit_region(&doc.elements, converted.extent)?;
        let options_ai = redraw_options(redraw)?;
        let agent = agent_from_request(&redraw.agent, driver.available_agent());
        let approved: BTreeSet<String> = converted
            .assets
            .iter()
            .map(|asset| asset.name.clone())
            .collect();
        let work = source
            .stage
            .dir
            .join(format!("redraw-{}", uuid::Uuid::new_v4().simple()));
        let result = (|| -> Result<Additions, BridgeFault> {
            crate::canvas_api::render::private_directory(&work).map_err(|e| {
                BridgeFault::Failed(format!("Cannot create the AI work folder: {e}"))
            })?;
            let work_assets = work.join("assets");
            crate::canvas_api::render::private_directory(&work_assets).map_err(|e| {
                BridgeFault::Failed(format!("Cannot create the AI work folder: {e}"))
            })?;
            for name in &approved {
                let path = source.stage.path_for(name);
                let meta = fs::symlink_metadata(&path)
                    .map_err(|_| BridgeFault::Failed("An approved image is missing".into()))?;
                if !meta.is_file() {
                    return Err(BridgeFault::Failed(
                        "An approved image is not a regular file".into(),
                    ));
                }
                let bytes = fs::read(&path)
                    .map_err(|_| BridgeFault::Failed("An approved image cannot be read".into()))?;
                write_private_file(&work_assets.join(name), &bytes).map_err(BridgeFault::Failed)?;
            }
            let reference = self
                .reference_bytes_for_redraw(source, unit_info, cancel)
                .and_then(|bytes| {
                    crate::doc_import::redraw::ReferenceImage::from_bytes(bytes).ok()
                });
            if cancel.is_cancelled() {
                return Err(BridgeFault::Cancelled);
            }
            let mut request = ai::import::UnitRequest::new(doc, region, options_ai, agent)
                .with_assets(approved.iter().cloned())
                .with_model(redraw.model.clone())
                .with_instructions(redraw.instructions.clone());
            if let Some(reference) = reference {
                request = request.with_reference(reference);
            }
            let request = ai::import::UnitRequest {
                key: unit_info.key.clone(),
                ordinal: unit_info.ordinal,
                label: converted.label.clone(),
                ..request
            };
            let outcome = driver.run(request, &work, cancel).map_err(|message| {
                if cancel.is_cancelled() {
                    BridgeFault::Cancelled
                } else {
                    BridgeFault::Failed(format!("AI redraw failed: {message}"))
                }
            })?;
            if !outcome.accepted() {
                if cancel.is_cancelled()
                    || matches!(outcome.status, ai::import::UnitStatus::Cancelled)
                {
                    return Err(BridgeFault::Cancelled);
                }
                let reason = outcome
                    .fallback_reason
                    .clone()
                    .filter(|r| !r.trim().is_empty())
                    .or_else(|| {
                        let joined = outcome
                            .issues
                            .iter()
                            .map(|issue| issue.message.clone())
                            .collect::<Vec<_>>()
                            .join("; ");
                        (!joined.is_empty()).then_some(joined)
                    })
                    .unwrap_or_else(|| "the answer did not pass verification".into());
                return Err(BridgeFault::Failed(format!(
                    "AI redraw was not accepted: {reason}"
                )));
            }
            // Copy every approved or produced asset the accepted answer references or lists into
            // the source stage. Only allowlisted + provider-staged names can pass verification.
            let mut asset_names: BTreeSet<String> = outcome.assets.iter().cloned().collect();
            for element in &outcome.elements {
                if let Some(image) = &element.image {
                    asset_names.insert(image.asset.clone());
                }
            }
            let mut staged = Vec::new();
            for name in &asset_names {
                let produced = work_assets.join(name);
                let source_file = if fs::symlink_metadata(&produced).is_ok_and(|m| m.is_file()) {
                    produced
                } else {
                    source.stage.path_for(name)
                };
                let bytes = fs::read(&source_file)
                    .map_err(|_| BridgeFault::Failed("An AI image is missing".into()))?;
                let asset = source.stage.stage_verified_bytes(name, &bytes)?;
                staged.push(asset);
            }
            let mut elements = outcome.elements.clone();
            // The host owns the camera: keep the automatic scene element instead of trusting the
            // agent's draft (which strips cameras).
            if options.scenes
                && let Some(scene) = &converted.scene
            {
                elements.push(scene.clone());
            }
            let elements = remap_elements(&self.seed, source.token, &unit_info.key, elements)?;
            Ok(Additions {
                unit: unit_info.key.clone(),
                elements,
                assets: staged,
                issues: Vec::new(),
            })
        })();
        let _ = fs::remove_dir_all(&work);
        result
    }
}

fn remap_elements(
    seed: &[u8; 16],
    token: u64,
    unit_key: &str,
    elements: Vec<Element>,
) -> Result<Vec<Element>, BridgeFault> {
    let mut mixed = *seed;
    let bytes = token.to_le_bytes();
    for (slot, byte) in mixed.iter_mut().take(8).zip(bytes) {
        *slot ^= byte;
    }
    let key = UnitKey::new(unit_key)
        .map_err(|error| BridgeFault::Failed(format!("Invalid unit key: {error}")))?;
    let mut allocator = IdAllocator::new(mixed, std::iter::empty::<String>());
    let remapped = allocator
        .remap_elements(&elements, &key, Some(Author::Import))
        .map_err(|error| BridgeFault::Failed(format!("Cannot assign imported IDs: {error}")))?;
    Ok(remapped.elements)
}

fn unit_region(elements: &[Element], extent: [f32; 2]) -> Result<[f32; 4], BridgeFault> {
    let mut bounds: Option<[f32; 4]> = None;
    for element in elements {
        let mut min_x = element.x;
        let mut min_y = element.y;
        let mut max_x = element.x + element.w;
        let mut max_y = element.y + element.h;
        for point in &element.points {
            min_x = min_x.min(point[0]);
            min_y = min_y.min(point[1]);
            max_x = max_x.max(point[0]);
            max_y = max_y.max(point[1]);
        }
        if ![min_x, min_y, max_x, max_y].iter().all(|n| n.is_finite()) {
            continue;
        }
        bounds = Some(match bounds {
            None => [min_x, min_y, max_x, max_y],
            Some(b) => [
                b[0].min(min_x),
                b[1].min(min_y),
                b[2].max(max_x),
                b[3].max(max_y),
            ],
        });
    }
    let [mut left, mut top, mut right, mut bottom] =
        bounds.unwrap_or([0.0, 0.0, extent[0], extent[1]]);
    if right - left < 1.0 {
        right = left + 1.0;
    }
    if bottom - top < 1.0 {
        bottom = top + 1.0;
    }
    for value in [left, top, right, bottom] {
        if !value.is_finite() || value.abs() > 900_000.0 {
            return Err(BridgeFault::Failed(
                "The unit bounds are outside the redraw coordinate limit".into(),
            ));
        }
    }
    left = left.max(-900_000.0);
    top = top.max(-900_000.0);
    Ok([
        left,
        top,
        right.min(left + 900_000.0),
        bottom.min(top + 900_000.0),
    ])
}

fn redraw_options(
    redraw: &RedrawOptions,
) -> Result<crate::doc_import::redraw::Options, BridgeFault> {
    use crate::doc_import::redraw::{Content, Images, Layout, Options};
    if redraw.instructions.chars().count() > super::bridge::MAX_INSTRUCTIONS {
        return Err(BridgeFault::Failed(format!(
            "Instructions are longer than {} characters",
            super::bridge::MAX_INSTRUCTIONS
        )));
    }
    let options = Options {
        content: match redraw.content {
            ContentChoice::Preserve => Content::Preserve,
            ContentChoice::Simplify => Content::Simplify,
            ContentChoice::Rewrite => Content::Rewrite,
        },
        layout: match redraw.layout {
            LayoutChoice::Preserve => Layout::Preserve,
            LayoutChoice::Improve => Layout::Improve,
            LayoutChoice::Redesign => Layout::Redesign,
        },
        images: match redraw.images {
            ImageChoice::Reuse => Images::Reuse,
            ImageChoice::Redraw => Images::Redraw,
        },
        instructions: redraw.instructions.clone(),
        model: redraw.model.clone(),
        style: match &redraw.style {
            StyleChoice::Original | StyleChoice::Clean | StyleChoice::Hand => None,
            StyleChoice::Saved(slug) => {
                crate::styles::read(slug).map_err(|message| {
                    BridgeFault::Failed(format!("The chosen style is not available: {message}"))
                })?;
                Some(slug.clone())
            }
        },
        look: match &redraw.style {
            StyleChoice::Clean => Some("clean".into()),
            StyleChoice::Hand => Some("hand".into()),
            StyleChoice::Original | StyleChoice::Saved(_) => None,
        },
        approved_numbers: Vec::new(),
    };
    options
        .validate()
        .map_err(|message| BridgeFault::Failed(message))?;
    Ok(options)
}

fn agent_from_request(name: &str, fallback: Agent) -> Agent {
    let trimmed = name.trim();
    Agent::ALL
        .into_iter()
        .find(|agent| {
            agent.name().eq_ignore_ascii_case(trimmed) || agent.slug().eq_ignore_ascii_case(trimmed)
        })
        .or_else(|| Agent::from_slug(trimmed))
        .unwrap_or(fallback)
}

fn to_bridge_format(format: InputFormat) -> SourceFormat {
    use crate::doc_import::extensions::Format as E;
    match format {
        InputFormat::Core(Format::Pptx) => SourceFormat::Pptx,
        InputFormat::Core(Format::Pdf) => SourceFormat::Pdf,
        InputFormat::Core(Format::Xlsx) => SourceFormat::Xlsx,
        InputFormat::Extension(E::Drawio) => SourceFormat::Drawio,
        InputFormat::Extension(E::Vsdx) => SourceFormat::Vsdx,
        InputFormat::Extension(E::Docx) => SourceFormat::Docx,
        InputFormat::Extension(E::Odp) => SourceFormat::Odp,
        InputFormat::Extension(E::Ods) => SourceFormat::Ods,
        InputFormat::Extension(E::Excalidraw) => SourceFormat::Excalidraw,
        InputFormat::Extension(E::Html) => SourceFormat::Html,
        InputFormat::Extension(E::Json) => SourceFormat::Json,
        InputFormat::Extension(E::Ipynb) => SourceFormat::Ipynb,
        InputFormat::Extension(E::Marp) => SourceFormat::Marp,
    }
}

fn from_bridge_format(format: SourceFormat) -> InputFormat {
    use crate::doc_import::extensions::Format as E;
    match format {
        SourceFormat::Pptx => InputFormat::Core(Format::Pptx),
        SourceFormat::Pdf => InputFormat::Core(Format::Pdf),
        SourceFormat::Xlsx => InputFormat::Core(Format::Xlsx),
        SourceFormat::Drawio => InputFormat::Extension(E::Drawio),
        SourceFormat::Vsdx => InputFormat::Extension(E::Vsdx),
        SourceFormat::Docx => InputFormat::Extension(E::Docx),
        SourceFormat::Odp => InputFormat::Extension(E::Odp),
        SourceFormat::Ods => InputFormat::Extension(E::Ods),
        SourceFormat::Excalidraw => InputFormat::Extension(E::Excalidraw),
        SourceFormat::Html => InputFormat::Extension(E::Html),
        SourceFormat::Json => InputFormat::Extension(E::Json),
        SourceFormat::Ipynb => InputFormat::Extension(E::Ipynb),
        SourceFormat::Marp => InputFormat::Extension(E::Marp),
    }
}

fn to_bridge_kind(kind: crate::doc_import::types::UnitKind) -> UnitKind {
    match kind {
        crate::doc_import::types::UnitKind::Slide => UnitKind::Slide,
        crate::doc_import::types::UnitKind::Page => UnitKind::Page,
        crate::doc_import::types::UnitKind::Sheet => UnitKind::Sheet,
    }
}

fn to_bridge_severity(severity: CoreSeverity) -> Severity {
    match severity {
        CoreSeverity::Info => Severity::Info,
        CoreSeverity::Warn => Severity::Warn,
        CoreSeverity::Block => Severity::Block,
    }
}

fn to_bridge_issue(issue: &formats::ReportIssue) -> Issue {
    Issue {
        code: issue.code.clone(),
        severity: to_bridge_severity(issue.severity),
        unit: issue.unit_key.clone(),
        count: issue.count,
        detail: issue.detail.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let local = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/smart_import")
            .join(name);
        fs::read(&local).unwrap_or_else(|e| panic!("fixture {}: {e}", local.display()))
    }

    #[test]
    fn real_backend_is_available_for_pptx_pdf_and_xlsx() {
        let backend = RealBackend::default();
        assert!(backend.available());
        let formats = formats::available_formats();
        assert!(formats.contains(&InputFormat::Core(Format::Pptx)));
        assert!(formats.contains(&InputFormat::Core(Format::Pdf)));
        assert!(formats.contains(&InputFormat::Core(Format::Xlsx)));
        assert!(formats.contains(&InputFormat::Extension(
            crate::doc_import::extensions::Format::Drawio
        )));
        assert!(!backend.redraw_available());
    }

    #[test]
    fn probing_deck_basic_reports_all_thirteen_slides_and_hidden_seven() {
        let backend = RealBackend::at(std::env::temp_dir().join(format!(
            "crtalo-backend-probe-{}",
            uuid::Uuid::new_v4().simple()
        )));
        let root = backend.root.clone();
        let dir = std::env::temp_dir().join(format!("si-probe-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("deck-basic.pptx");
        fs::write(&path, fixture("deck-basic.pptx")).unwrap();
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        assert_eq!(probe.format, SourceFormat::Pptx);
        assert_eq!(probe.units.len(), 13);
        assert_eq!(probe.units[0].ordinal, 1);
        assert_eq!(probe.units[0].label, "Quarterly Review");
        assert_eq!(probe.units[0].size_pt, Some([960.0, 540.0]));
        assert!(probe.units[0].objects > 0);
        assert_eq!(probe.units[6].ordinal, 7);
        assert!(probe.units[6].hidden);
        assert!(!probe.units[1].hidden);
        let token = probe.source;
        backend.discard(token);
        assert!(!root.join(format!("source-{}", token.0)).exists());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn converting_a_slide_returns_native_elements_assets_and_a_scene() {
        let dir = std::env::temp_dir().join(format!("si-conv-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("deck-basic.pptx");
        fs::write(&path, fixture("deck-basic.pptx")).unwrap();
        let backend = RealBackend::default();
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        let unit = probe.units[0].key.clone();
        let additions = backend
            .convert(
                probe.source,
                &unit,
                Mode::Automatic,
                ConvertOptions {
                    scenes: true,
                    notes: true,
                    pdf_mode: PdfMode::Editable,
                },
                None,
                &Cancel::new(),
            )
            .unwrap();
        assert!(additions.elements.iter().any(|e| e.kind == "text"));
        assert!(additions.elements.iter().any(|e| e.kind == "image"));
        assert!(additions.elements.iter().any(|e| e.kind == "scene"));
        assert_eq!(additions.assets.len(), 1);
        assert!(additions.assets[0].path.exists());
        assert_eq!(
            additions.assets[0].name,
            additions
                .elements
                .iter()
                .find_map(|e| e.image.as_ref().map(|i| i.asset.clone()))
                .unwrap()
        );
        let doc = Document {
            elements: additions.elements.clone(),
            ..Document::default()
        };
        doc.validate().unwrap();
        // Turning scenes off drops only the scene element.
        let no_scenes = backend
            .convert(
                probe.source,
                &unit,
                Mode::Automatic,
                ConvertOptions {
                    scenes: false,
                    notes: true,
                    pdf_mode: PdfMode::Editable,
                },
                None,
                &Cancel::new(),
            )
            .unwrap();
        assert!(no_scenes.elements.iter().all(|e| e.kind != "scene"));
        backend.discard(probe.source);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn converting_a_workbook_sheet_returns_native_section_and_xlsx_picture_asset() {
        let dir = std::env::temp_dir().join(format!("si-xlsx-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("workbook-basic.xlsx");
        fs::write(&path, fixture("workbook-basic.xlsx")).unwrap();
        let backend = RealBackend::default();
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        assert_eq!(probe.format, SourceFormat::Xlsx);
        assert_eq!(probe.units.len(), 4);
        assert_eq!(probe.units[3].ordinal, 4);
        assert!(probe.units[3].hidden);
        let summary = probe.units[0].key.clone();
        let additions = backend
            .convert(
                probe.source,
                &summary,
                Mode::Automatic,
                ConvertOptions {
                    scenes: true,
                    notes: false,
                    pdf_mode: PdfMode::Editable,
                },
                None,
                &Cancel::new(),
            )
            .unwrap();
        assert!(additions.elements.iter().any(|e| e.kind == "table"));
        assert!(additions.elements.iter().any(|e| e.kind == "chart"));
        assert!(additions.elements.iter().any(|e| e.kind == "scene"));
        assert!(additions.elements.iter().any(|e| e.kind == "text"));
        assert!(!additions.elements.iter().any(|e| e.kind == "rect" && e.locked));
        let doc = Document {
            elements: additions.elements.clone(),
            ..Document::default()
        };
        doc.validate().unwrap();
        backend.discard(probe.source);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn converting_a_rotated_pdf_page_returns_native_elements_and_scene() {
        let dir = std::env::temp_dir().join(format!("si-pdf-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pages-rotated.pdf");
        fs::write(&path, fixture("pages-rotated.pdf")).unwrap();
        let backend = RealBackend::default();
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        assert_eq!(probe.format, SourceFormat::Pdf);
        assert_eq!(probe.units.len(), 5);
        assert_eq!(probe.units[3].size_pt, Some([752.0, 572.0]));
        let key = probe.units[3].key.clone();
        let additions = backend
            .convert(
                probe.source,
                &key,
                Mode::Automatic,
                ConvertOptions {
                    scenes: true,
                    notes: false,
                    pdf_mode: PdfMode::Editable,
                },
                None,
                &Cancel::new(),
            )
            .unwrap();
        assert!(additions.elements.iter().any(|e| e.kind == "text"));
        let scene = additions
            .elements
            .iter()
            .find(|e| e.kind == "scene")
            .expect("page scene");
        assert!((scene.w - 752.0 * 4.0 / 3.0).abs() < 0.1);
        assert!((scene.h - 572.0 * 4.0 / 3.0).abs() < 0.1);
        assert!(scene.scene.as_ref().unwrap().notes.is_none());
        let doc = Document {
            elements: additions.elements.clone(),
            ..Document::default()
        };
        doc.validate().unwrap();
        backend.discard(probe.source);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discard_removes_the_private_stage_directory() {
        let dir =
            std::env::temp_dir().join(format!("si-discard-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("deck-basic.pptx");
        fs::write(&path, fixture("deck-basic.pptx")).unwrap();
        let backend = RealBackend::new();
        let root = backend.root.clone();
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        let stage = root.join(format!("source-{}", probe.source.0));
        assert!(stage.is_dir());
        let key = probe.units[0].key.clone();
        backend
            .convert(
                probe.source,
                &key,
                Mode::Automatic,
                ConvertOptions {
                    scenes: true,
                    notes: true,
                    pdf_mode: PdfMode::Editable,
                },
                None,
                &Cancel::new(),
            )
            .unwrap();
        backend.discard(probe.source);
        assert!(!stage.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    struct PngReference;

    impl ReferenceDriver for PngReference {
        fn render_pdf(
            &self,
            _input: &Path,
            _page: u32,
            _unit: &str,
            _work_root: &Path,
            cancel: &Cancel,
        ) -> Result<ReferenceRaster, BridgeFault> {
            if cancel.is_cancelled() {
                return Err(BridgeFault::Cancelled);
            }
            Ok(ReferenceRaster {
                png: crate::canvas_api::testing::png(64, 48),
                pixels: [64, 48],
                renderer: "test renderer 1".into(),
            })
        }
    }

    #[test]
    fn reference_for_non_pdf_formats_is_unavailable_with_an_honest_format_reason() {
        let dir =
            std::env::temp_dir().join(format!("si-ref-reason-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let backend = RealBackend::default();
        let cancel = Cancel::new();

        let deck = dir.join("deck-basic.pptx");
        fs::write(&deck, fixture("deck-basic.pptx")).unwrap();
        let probe = backend.probe(&deck, &cancel).unwrap();
        let error = backend
            .reference(probe.source, &probe.units[0].key, &cancel)
            .unwrap_err();
        match error {
            BridgeFault::Unavailable(message) => {
                assert!(message.contains("Original not rendered"), "{message}");
                assert!(
                    message.contains("PowerPoint")
                        && message.contains("no safe local reference renderer"),
                    "{message}"
                );
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
        backend.discard(probe.source);

        let book = dir.join("workbook-basic.xlsx");
        fs::write(&book, fixture("workbook-basic.xlsx")).unwrap();
        let probe = backend.probe(&book, &cancel).unwrap();
        match backend
            .reference(probe.source, &probe.units[0].key, &cancel)
            .unwrap_err()
        {
            BridgeFault::Unavailable(message) => {
                assert!(message.contains("Excel"), "{message}");
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
        backend.discard(probe.source);

        let diagram = dir.join("diagram.drawio");
        fs::write(
            &diagram,
            r#"<mxfile><diagram id="t1" name="Flow"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="a" value="Start" vertex="1" parent="1"><mxGeometry x="10" y="20" width="120" height="40" as="geometry"/></mxCell></root></mxGraphModel></diagram></mxfile>"#,
        )
        .unwrap();
        let probe = backend.probe(&diagram, &cancel).unwrap();
        match backend
            .reference(probe.source, &probe.units[0].key, &cancel)
            .unwrap_err()
        {
            BridgeFault::Unavailable(message) => {
                assert!(message.contains("draw.io"), "{message}");
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
        backend.discard(probe.source);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pdf_reference_is_rendered_staged_privately_and_removed_on_discard() {
        let dir =
            std::env::temp_dir().join(format!("si-ref-stage-{}", uuid::Uuid::new_v4().simple()));
        let root =
            std::env::temp_dir().join(format!("si-ref-root-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pages-rotated.pdf");
        fs::write(&path, fixture("pages-rotated.pdf")).unwrap();
        let backend = RealBackend::at_with_reference_driver(root.clone(), Arc::new(PngReference));
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        let key = probe.units[3].key.clone();
        let reference = backend
            .reference(probe.source, &key, &Cancel::new())
            .unwrap();
        assert_eq!(reference.renderer, "test renderer 1");
        assert_eq!(reference.pixels, [64, 48]);
        let stage = root.join(format!("source-{}", probe.source.0));
        assert!(
            reference.asset.path.starts_with(&stage),
            "reference stays in the private source stage"
        );
        let bytes = fs::read(&reference.asset.path).unwrap();
        assert_eq!(
            reference.asset.name,
            crate::assets::name_for(&bytes, "png"),
            "staged under its content address"
        );
        let pdf = stage.join("reference-source.pdf");
        assert!(pdf.is_file(), "the renderer input is a private staged copy");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&pdf).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(&reference.asset.path)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let cancel = Cancel::new();
        cancel.cancel();
        assert_eq!(
            backend.reference(probe.source, &key, &cancel).unwrap_err(),
            BridgeFault::Cancelled
        );
        assert!(
            backend
                .reference(probe.source, "missing", &Cancel::new())
                .is_err()
        );
        backend.discard(probe.source);
        assert!(!stage.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    fn poppler_available() -> bool {
        ["pdftocairo", "pdfinfo"]
            .iter()
            .all(|tool| std::process::Command::new(tool).arg("-v").output().is_ok())
    }

    #[test]
    fn pdf_reference_uses_the_isolated_poppler_renderer_when_available() {
        if !poppler_available() {
            eprintln!("SKIP: pdftocairo/pdfinfo not on PATH; isolated reference render not run");
            return;
        }
        use std::ffi::OsString;
        let helper = HelperCommand {
            program: std::env::current_exe().expect("test binary path"),
            args: [
                "--exact",
                "doc_import::render_host::tests::helper_entry",
                "--nocapture",
                "--test-threads=1",
            ]
            .iter()
            .map(OsString::from)
            .collect(),
            envs: vec![(
                OsString::from("CRTALO_RENDER_HELPER_TEST"),
                OsString::from("1"),
            )],
        };
        let dir =
            std::env::temp_dir().join(format!("si-ref-real-{}", uuid::Uuid::new_v4().simple()));
        let root = std::env::temp_dir().join(format!(
            "si-ref-real-root-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pages-rotated.pdf");
        fs::write(&path, fixture("pages-rotated.pdf")).unwrap();
        let backend = RealBackend::at_with_reference_driver(
            root.clone(),
            Arc::new(LiveReference::with_helper(helper)),
        );
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        let key = probe.units[3].key.clone();
        let reference = backend
            .reference(probe.source, &key, &Cancel::new())
            .expect("isolated Poppler reference render");
        assert!(
            reference.renderer.contains("poppler"),
            "{}",
            reference.renderer
        );
        let long_edge = reference.pixels[0].max(reference.pixels[1]);
        assert!(
            (1599..=1601).contains(&long_edge),
            "reference long edge should be about 1600 px, got {long_edge}"
        );
        let bytes = fs::read(&reference.asset.path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            crate::doc_import::render_host::png_dimensions(&bytes).unwrap(),
            (reference.pixels[0], reference.pixels[1])
        );
        if let Err(BridgeFault::Unavailable(reason)) =
            backend.reference(probe.source, &probe.units[0].key, &Cancel::new())
        {
            panic!("second PDF page should render too: {reason}");
        }
        backend.discard(probe.source);
        assert!(
            std::fs::read_dir(&root).map_or(true, |mut entries| entries.next().is_none()),
            "the source stage is removed on discard"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redraw_options_pass_a_saved_style_slug_and_refuse_unusable_styles() {
        let _folder = crate::styles::test_folder("import-redraw-options");
        crate::styles::create("Ink", None).unwrap();
        crate::styles::compile("ink").unwrap();
        crate::styles::create("Draft", None).unwrap();
        let redraw = |style: StyleChoice| RedrawOptions {
            agent: "Claude".into(),
            model: String::new(),
            style,
            content: ContentChoice::Preserve,
            layout: LayoutChoice::Preserve,
            images: ImageChoice::Reuse,
            instructions: String::new(),
        };
        assert_eq!(
            redraw_options(&redraw(StyleChoice::Saved("ink".into())))
                .unwrap()
                .style
                .as_deref(),
            Some("ink")
        );
        assert_eq!(
            redraw_options(&redraw(StyleChoice::Saved("default".into())))
                .unwrap()
                .style
                .as_deref(),
            Some("default")
        );
        let original = redraw_options(&redraw(StyleChoice::Original)).unwrap();
        assert_eq!(original.style, None);
        assert_eq!(original.look, None);
        let clean = redraw_options(&redraw(StyleChoice::Clean)).unwrap();
        assert_eq!(clean.style, None, "Clean is a look, not a saved style slug");
        assert_eq!(clean.look.as_deref(), Some("clean"));
        let hand = redraw_options(&redraw(StyleChoice::Hand)).unwrap();
        assert_eq!(hand.style, None);
        assert_eq!(hand.look.as_deref(), Some("hand"));
        // A person's style may itself be called Clean; its slug must stay a saved style.
        crate::styles::create("Clean", None).unwrap();
        crate::styles::compile("clean").unwrap();
        let saved_clean = redraw_options(&redraw(StyleChoice::Saved("clean".into()))).unwrap();
        assert_eq!(saved_clean.style.as_deref(), Some("clean"));
        assert_eq!(saved_clean.look, None);
        let uncompiled = redraw_options(&redraw(StyleChoice::Saved("draft".into()))).unwrap_err();
        assert!(
            matches!(uncompiled, BridgeFault::Failed(ref message) if message.contains("not compiled")),
            "{uncompiled:?}"
        );
        let unknown = redraw_options(&redraw(StyleChoice::Saved("missing".into()))).unwrap_err();
        assert!(
            matches!(unknown, BridgeFault::Failed(ref message) if message.contains("No style")),
            "{unknown:?}"
        );
    }
}

#[cfg(test)]
mod extension_tests {
    use super::*;
    use crate::doc_import::extensions::Format as E;

    #[test]
    fn drawio_probes_and_converts_with_remapped_bindings() {
        let dir = std::env::temp_dir().join(format!("si-drawio-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("diagram.drawio");
        let xml = r##"<mxfile><diagram id="t1" name="Flow"><mxGraphModel><root>
          <mxCell id="0"/><mxCell id="1" parent="0"/>
          <mxCell id="a" value="Start" style="rounded=1;fillColor=#dae8fc;strokeColor=#6c8ebf;" vertex="1" parent="1">
            <mxGeometry x="10" y="20" width="120" height="40" as="geometry"/>
          </mxCell>
          <mxCell id="b" value="End" style="ellipse;fillColor=#d5e8d4;" vertex="1" parent="1">
            <mxGeometry x="220" y="20" width="100" height="40" as="geometry"/>
          </mxCell>
          <mxCell id="e" style="edgeStyle=orthogonalEdgeStyle;endArrow=classic;" edge="1" parent="1" source="a" target="b">
            <mxGeometry relative="1" as="geometry"/>
          </mxCell>
        </root></mxGraphModel></diagram></mxfile>"##;
        fs::write(&path, xml).unwrap();
        let backend = RealBackend::default();
        let probe = backend.probe(&path, &Cancel::new()).unwrap();
        assert_eq!(probe.format, SourceFormat::Drawio);
        assert_eq!(probe.units.len(), 1);
        assert_eq!(probe.units[0].label, "Flow");
        let additions = backend
            .convert(
                probe.source,
                &probe.units[0].key,
                Mode::Automatic,
                ConvertOptions {
                    scenes: true,
                    notes: false,
                    pdf_mode: PdfMode::Editable,
                },
                None,
                &Cancel::new(),
            )
            .unwrap();
        let rect = additions
            .elements
            .iter()
            .find(|e| e.label.as_deref() == Some("Start"))
            .unwrap();
        let arrow = additions
            .elements
            .iter()
            .find(|e| e.kind == "arrow")
            .unwrap();
        let bindings = arrow.bindings.as_ref().expect("bound arrow");
        assert_eq!(bindings.start_id.as_deref(), Some(rect.id.as_str()));
        assert!(additions.elements.iter().any(|e| e.kind == "scene"));
        let doc = Document {
            elements: additions.elements.clone(),
            ..Document::default()
        };
        doc.validate().unwrap();
        backend.discard(probe.source);
        let _ = fs::remove_dir_all(&dir);
        assert!(formats::available_formats().contains(&InputFormat::Extension(E::Drawio)));
        assert!(formats::available_formats().contains(&InputFormat::Extension(E::Marp)));
    }
}
