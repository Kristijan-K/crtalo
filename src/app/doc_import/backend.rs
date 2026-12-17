//! The real Smart Import backend bridge.
//!
//! The window talks to [`ImportBackend`]; this module adapts that port to the shared core in
//! `crate::doc_import` (snapshot → reader probe → extract → lower). The format readers, lowering
//! and planning are still being wired by their own work packages, so [`RealBackend::available`]
//! follows the core registry switch. Until a format module is registered, [`super::bridge::default_backend`]
//! keeps returning [`super::bridge::NoBackend`], and no menu or paste route pretends an import works.
//!
//! Assets produced by a reader are kept in a private per-source stage directory under a random
//! private root. They are content-addressed (`sha256-<hex>.<ext>`) and checked by
//! [`Stage`] before a file is written. Nothing here touches the drawing or its asset folder:
//! only `publish.rs` installs staged assets, on Apply.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::bridge::{
    Additions, Cancel, ConvertOptions, Fault as BridgeFault, ImportBackend, Issue, Mode, Probe,
    RedrawOptions, Severity, SourceFormat, SourceToken, StagedAsset, UNAVAILABLE_REASON, UnitInfo,
    UnitKind,
};
use crate::assets;
use crate::doc_import::api::{AssetLookup, BlobStore, EventSink, LowerCtx, ReadCtx, StageSink};
use crate::doc_import::capabilities::{self, Caps};
use crate::doc_import::registry;
use crate::doc_import::types::{
    self as core, AssetKey, BlobId, CancelFlag, Conversion, Fault as CoreFault, Format, Snapshot,
    SourceId, UnitKey, UnitSpec,
};

/// Largest source file admitted by the window bridge, in bytes (§4.2).
pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
/// Largest total of staged assets held for one source, in bytes (§4.2 / §8.2).
pub const MAX_STAGE_ASSETS: u64 = 256 * 1024 * 1024;

/// Whether a format module is registered with the shared core. The reference-based readers
/// currently in the tree are not registered yet, so this stays false until integration turns on
/// the adapter registry.
pub fn formats_available() -> bool {
    registry::IMPORT_ENABLED
}

/// The real backend: private source snapshots and a format-adapter pipeline. It implements the
/// same narrow port as [`super::bridge::NoBackend`] and the test fake, and never writes drawing
/// state.
pub struct RealBackend {
    root: PathBuf,
    next: AtomicU64,
    sources: Mutex<HashMap<u64, Arc<Source>>>,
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
        Self::at(root)
    }

    pub(crate) fn at(root: PathBuf) -> Self {
        Self {
            root,
            next: AtomicU64::new(0),
            sources: Mutex::new(HashMap::new()),
        }
    }

    fn lock_sources(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, HashMap<u64, Arc<Source>>>, BridgeFault> {
        self.sources
            .lock()
            .map_err(|_| BridgeFault::Failed("The import stage is unavailable".into()))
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
    snapshot: Snapshot,
    format: Format,
    bytes: Arc<[u8]>,
    stage: Arc<Stage>,
    caps: Caps,
}

impl BlobStore for Source {
    fn len(&self, blob: BlobId) -> Result<u64, CoreFault> {
        if blob != self.snapshot.blob {
            return Err(CoreFault::Io("unknown source blob".into()));
        }
        Ok(self.bytes.len() as u64)
    }

    fn read_at(&self, blob: BlobId, offset: u64, buf: &mut [u8]) -> Result<usize, CoreFault> {
        if blob != self.snapshot.blob {
            return Err(CoreFault::Io("unknown source blob".into()));
        }
        let offset = offset as usize;
        if offset >= self.bytes.len() {
            return Ok(0);
        }
        let count = buf.len().min(self.bytes.len() - offset);
        buf[..count].copy_from_slice(&self.bytes[offset..offset + count]);
        Ok(count)
    }
}

impl EventSink for NoEvents {
    fn emit(&self, _: crate::doc_import::jobs::events::EventKind) {}
}

struct NoEvents;

/// A private directory for one source's content-addressed staged assets.
struct Stage {
    dir: PathBuf,
    state: Mutex<StageState>,
}

#[derive(Default)]
struct StageState {
    assets: HashMap<AssetKey, StagedEntry>,
    total: u64,
}

struct StagedEntry {
    asset: StagedAsset,
    natural: [f64; 2],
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
        Self {
            dir,
            state: Mutex::new(StageState::default()),
        }
    }

    /// Validates image bytes, writes them under their content-addressed name in the private
    /// stage, and returns their key. The same bytes always map to one file and one key.
    fn put_bytes(&self, bytes: &[u8]) -> Result<AssetKey, CoreFault> {
        if bytes.len() as u64 > assets::MAX_BYTES {
            return Err(CoreFault::Budget("an image is larger than 32 MiB".into()));
        }
        let (extension, natural) =
            assets::sniff(bytes).map_err(|error| CoreFault::Malformed(error.to_string()))?;
        let key = AssetKey::of(bytes);
        let name = assets::name_for(bytes, extension);
        let mut state = self
            .state
            .lock()
            .map_err(|_| CoreFault::Internal("asset stage is poisoned".into()))?;
        if state.assets.contains_key(&key) {
            return Ok(key);
        }
        let total = state
            .total
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| CoreFault::Budget("the staged images are too large".into()))?;
        if total > MAX_STAGE_ASSETS {
            return Err(CoreFault::Budget(
                "the staged images are larger than 256 MiB".into(),
            ));
        }
        let path = self.dir.join(&name);
        write_private_file(&path, bytes)?;
        state.total = total;
        state.assets.insert(
            key,
            StagedEntry {
                asset: StagedAsset { name, path },
                natural: [f64::from(natural[0]), f64::from(natural[1])],
            },
        );
        Ok(key)
    }

    fn staged_for(&self, keys: &[AssetKey]) -> Result<Vec<StagedAsset>, CoreFault> {
        let state = self
            .state
            .lock()
            .map_err(|_| CoreFault::Internal("asset stage is poisoned".into()))?;
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for key in keys {
            let entry = state.assets.get(key).ok_or_else(|| {
                CoreFault::Internal("a lowered element refers to an unstaged image".into())
            })?;
            if seen.insert(entry.asset.name.clone()) {
                out.push(entry.asset.clone());
            }
        }
        Ok(out)
    }
}

impl StageSink for Stage {
    fn put(&self, bytes: &[u8]) -> Result<AssetKey, CoreFault> {
        self.put_bytes(bytes)
    }
}

impl AssetLookup for Stage {
    fn natural(&self, key: &AssetKey) -> Option<[f64; 2]> {
        let state = self.state.lock().ok()?;
        state.assets.get(key).map(|entry| entry.natural)
    }
}

/// Writes a private file (mode 0600 on Unix) under a checked content-addressed name, leaving an
/// identical existing file alone and refusing one with different content.
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), CoreFault> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)
            .map_err(|e| CoreFault::Io(format!("cannot create the stage: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
    }
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.is_file() || meta.len() != bytes.len() as u64 {
            return Err(CoreFault::Io(
                "a staged image conflicts with its name".into(),
            ));
        }
        let existing = fs::read(path).map_err(|e| CoreFault::Io(e.to_string()))?;
        if existing == bytes {
            return Ok(());
        }
        return Err(CoreFault::Io(
            "a staged image conflicts with its content name".into(),
        ));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !crate::scene::valid_asset(&name) {
        return Err(CoreFault::Io("unsafe staged asset name".into()));
    }
    let parent = path
        .parent()
        .ok_or_else(|| CoreFault::Io("the stage has no directory".into()))?;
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
        .map_err(|e| CoreFault::Io(format!("cannot write the stage: {e}")))?;
    let result = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| CoreFault::Io(format!("cannot write the stage: {e}")));
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    fs::rename(&temp, path).map_err(|e| {
        let _ = fs::remove_file(&temp);
        CoreFault::Io(format!("cannot keep the staged image: {e}"))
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

impl ImportBackend for RealBackend {
    fn available(&self) -> bool {
        formats_available()
    }

    fn redraw_available(&self) -> bool {
        false
    }

    fn probe(&self, path: &Path, cancel: &Cancel) -> Result<Probe, BridgeFault> {
        if !self.available() {
            return Err(BridgeFault::Unavailable(UNAVAILABLE_REASON.into()));
        }
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let format = Format::from_extension(extension).ok_or_else(|| {
            BridgeFault::Failed(
                "Unsupported document type: choose a PowerPoint, PDF or Excel file".into(),
            )
        })?;
        let (bytes, name) = read_source(path, cancel)?;
        let token = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let snapshot = Snapshot {
            id: SourceId::of(&bytes),
            name,
            kind: format,
            size: bytes.len() as u64,
            blob: BlobId(token),
        };
        let stage = Arc::new(Stage::new(self.root.join(format!("source-{token}"))));
        let source = Arc::new(Source {
            snapshot: snapshot.clone(),
            format,
            bytes: Arc::from(bytes),
            stage,
            caps: capabilities::probe(),
        });
        let reader = registry::reader_for(format).map_err(to_bridge_fault)?;
        let flag = CancelFlag::new();
        if cancel.is_cancelled() {
            flag.cancel();
        }
        let events = NoEvents;
        let cx = ReadCtx {
            blobs: source.as_ref(),
            stage: source.stage.as_ref(),
            caps: &source.caps,
            cancel: &flag,
            deadline: None,
            events: &events,
        };
        let manifest = reader.probe(&snapshot, &cx).map_err(to_bridge_fault)?;
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let units = manifest
            .units
            .iter()
            .map(|unit| UnitInfo {
                key: unit.key.as_str().to_owned(),
                ordinal: unit.ordinal,
                kind: to_bridge_kind(unit.kind),
                label: unit.label.clone(),
                hidden: unit.hidden,
                size_pt: unit.size_pt.map(|[w, h]| [w as f32, h as f32]),
                objects: 0,
            })
            .collect();
        let issues = manifest
            .issues
            .iter()
            .cloned()
            .map(to_bridge_issue)
            .collect();
        self.lock_sources()?.insert(token, source);
        Ok(Probe {
            source: SourceToken(token),
            name: snapshot.name.clone(),
            format: to_bridge_format(format),
            bytes: snapshot.size,
            units,
            issues,
        })
    }

    fn convert(
        &self,
        source: SourceToken,
        unit: &str,
        mode: Mode,
        options: ConvertOptions,
        _redraw: Option<&RedrawOptions>,
        cancel: &Cancel,
    ) -> Result<Additions, BridgeFault> {
        if !self.available() {
            return Err(BridgeFault::Unavailable(UNAVAILABLE_REASON.into()));
        }
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        if mode == Mode::Redraw {
            return Err(BridgeFault::Unavailable(
                "AI redraw is not available in this build".into(),
            ));
        }
        let source = self
            .lock_sources()?
            .get(&source.0)
            .cloned()
            .ok_or_else(|| BridgeFault::Failed("The import source is no longer open".into()))?;
        let key = UnitKey::new(unit).map_err(to_bridge_fault)?;
        let reader = registry::reader_for(source.format).map_err(to_bridge_fault)?;
        let flag = CancelFlag::new();
        let events = NoEvents;
        let cx = ReadCtx {
            blobs: source.as_ref(),
            stage: source.stage.as_ref(),
            caps: &source.caps,
            cancel: &flag,
            deadline: None,
            events: &events,
        };
        let spec = UnitSpec {
            key: key.clone(),
            mode: core::Mode::Auto,
            conversion: Conversion::Editable,
            ocr: false,
            include_hidden: true,
        };
        let unit_ir = reader
            .extract(&source.snapshot, &spec, &cx)
            .map_err(to_bridge_fault)?;
        let convert = core::ConvertOptions {
            conversion: Conversion::Editable,
            notes: options.notes,
            ocr: false,
            include_charts: true,
        };
        let lower_cx = LowerCtx {
            assets: source.stage.as_ref(),
            caps: &source.caps,
            cancel: &flag,
        };
        let local = crate::doc_import::api::lower(&unit_ir, &convert, &lower_cx)
            .map_err(to_bridge_fault)?;
        if cancel.is_cancelled() {
            return Err(BridgeFault::Cancelled);
        }
        let assets = source
            .stage
            .staged_for(&local.assets)
            .map_err(to_bridge_fault)?;
        let issues = local.issues.iter().cloned().map(to_bridge_issue).collect();
        Ok(Additions {
            unit: unit.to_owned(),
            elements: local.elements,
            assets,
            issues,
        })
    }

    fn discard(&self, source: SourceToken) {
        if let Ok(mut sources) = self.sources.lock() {
            let _ = sources.remove(&source.0);
        }
    }
}

fn to_bridge_format(format: Format) -> SourceFormat {
    match format {
        Format::Pptx => SourceFormat::Pptx,
        Format::Pdf => SourceFormat::Pdf,
        Format::Xlsx => SourceFormat::Xlsx,
    }
}

fn to_bridge_kind(kind: core::UnitKind) -> UnitKind {
    match kind {
        core::UnitKind::Slide => UnitKind::Slide,
        core::UnitKind::Page => UnitKind::Page,
        core::UnitKind::Sheet => UnitKind::Sheet,
    }
}

fn to_bridge_severity(severity: core::Severity) -> Severity {
    match severity {
        core::Severity::Info => Severity::Info,
        core::Severity::Warn => Severity::Warn,
        core::Severity::Block => Severity::Block,
    }
}

fn to_bridge_issue(issue: core::Issue) -> Issue {
    Issue {
        code: issue.code.as_str().to_owned(),
        severity: to_bridge_severity(issue.severity),
        unit: issue.unit.map(|unit| unit.as_str().to_owned()),
        count: issue.count,
        detail: issue.detail,
    }
}

fn to_bridge_fault(fault: CoreFault) -> BridgeFault {
    match fault {
        CoreFault::Cancelled => BridgeFault::Cancelled,
        CoreFault::Unsupported(message) | CoreFault::Capability(message) => {
            BridgeFault::Unavailable(message)
        }
        other => BridgeFault::Failed(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        crate::canvas_api::testing::png(w, h)
    }

    fn temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "crtalo-import-backend-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ))
    }

    #[test]
    fn real_backend_is_unavailable_until_a_format_module_is_registered() {
        let backend = RealBackend::default();
        assert!(!backend.available());
        assert!(!backend.redraw_available());
        let cancel = Cancel::new();
        assert!(matches!(
            backend.probe(Path::new("/tmp/deck.pptx"), &cancel),
            Err(BridgeFault::Unavailable(ref message)) if message == UNAVAILABLE_REASON
        ));
        assert!(matches!(
            backend.convert(
                SourceToken(1),
                "s1",
                Mode::Automatic,
                ConvertOptions {
                    scenes: true,
                    notes: true,
                },
                None,
                &cancel,
            ),
            Err(BridgeFault::Unavailable(ref message)) if message == UNAVAILABLE_REASON
        ));
    }

    #[test]
    fn stage_assets_are_content_addressed_private_and_removed_with_the_stage() {
        let root = temp_dir("stage");
        let assets_dir = root.join("assets");
        let bytes = png(24, 16);
        let key;
        {
            let stage = Stage::new(assets_dir.clone());
            key = stage.put_bytes(&bytes).unwrap();
            assert_eq!(key, AssetKey::of(&bytes));
            assert_eq!(stage.natural(&key), Some([24.0, 16.0]));
            let staged = stage.staged_for(&[key]).unwrap();
            assert_eq!(staged.len(), 1);
            assert_eq!(
                staged[0].name,
                assets::name_for(&bytes, "png"),
                "the staged name is content-addressed"
            );
            assert!(staged[0].path.starts_with(&assets_dir));
            assert_eq!(fs::read(&staged[0].path).unwrap(), bytes);
            // Repeated bytes reuse the same staged file.
            assert_eq!(stage.put_bytes(&bytes).unwrap(), key);
            assert_eq!(stage.staged_for(&[key]).unwrap().len(), 1);
            // Non-image bytes are refused before any file is written.
            let bad = b"not an image";
            assert!(matches!(stage.put_bytes(bad), Err(CoreFault::Malformed(_))));
            assert!(!assets_dir.join("bad").exists());
        }
        assert!(
            !assets_dir.exists(),
            "dropping the stage removes its private files"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reading_a_source_refuses_links_and_oversize_files() {
        let root = temp_dir("source");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("deck.pptx");
        fs::write(&file, b"PK\x03\x04").unwrap();
        let (bytes, name) = read_source(&file, &Cancel::new()).unwrap();
        assert_eq!(bytes, b"PK\x03\x04");
        assert_eq!(name, "deck.pptx");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = root.join("link.pptx");
            symlink(&file, &link).unwrap();
            assert!(read_source(&link, &Cancel::new()).is_err());
        }
        let cancel = Cancel::new();
        cancel.cancel();
        assert_eq!(read_source(&file, &cancel), Err(BridgeFault::Cancelled));
        let oversize = root.join("huge.pptx");
        let f = fs::File::create(&oversize).unwrap();
        f.set_len(MAX_SOURCE_BYTES + 1).unwrap();
        assert!(matches!(
            read_source(&oversize, &Cancel::new()),
            Err(BridgeFault::Failed(_))
        ));
        let _ = fs::remove_dir_all(&root);
    }
}
