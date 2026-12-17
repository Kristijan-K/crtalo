//! The traits and data an adapter or host uses (§3.1–3.2). Readers receive only [`ReadCtx`]: bounded
//! blob reads, a stage sink, capability results, a cancel flag, a deadline and an event sink. They
//! never receive a path, `AppState`, a `Store`, a transaction or a service handle.

use super::capabilities::Caps;
use super::jobs::events::EventKind;
use super::types::*;
use crate::scene::{Document, Element};
use std::sync::Arc;
use std::time::Instant;

/// Bounded, read-only access to a job's private snapshot. `read_at` never returns more than
/// `buf.len()` bytes; a read past the end returns 0.
pub trait BlobStore: Send + Sync {
    fn len(&self, blob: BlobId) -> Result<u64, Fault>;
    fn read_at(&self, blob: BlobId, offset: u64, buf: &mut [u8]) -> Result<usize, Fault>;
}

/// Stores validated bytes in the job's private stage and returns their content key. Bytes are
/// checked by the stage (type sniff, size, dimensions) before they are kept.
pub trait StageSink: Send + Sync {
    fn put(&self, bytes: &[u8]) -> Result<AssetKey, Fault>;
}

/// Receives events. Posting must not block on the UI.
pub trait EventSink: Send + Sync {
    fn emit(&self, kind: EventKind);
}

/// Resolves a staged asset's natural size, so lowering can check dimensions without reading bytes.
pub trait AssetLookup: Send + Sync {
    fn natural(&self, key: &AssetKey) -> Option<[f64; 2]>;
}

/// What a reader may use while probing or extracting.
pub struct ReadCtx<'a> {
    pub blobs: &'a dyn BlobStore,
    pub stage: &'a dyn StageSink,
    pub caps: &'a Caps,
    pub cancel: &'a CancelFlag,
    pub deadline: Option<Instant>,
    pub events: &'a dyn EventSink,
}

impl ReadCtx<'_> {
    /// Fails with `Cancelled` or a time-limit `Budget` fault. Readers call this between units of work.
    pub fn check(&self) -> Result<(), Fault> {
        if self.cancel.is_set() {
            return Err(Fault::Cancelled);
        }
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(Fault::Budget("time limit reached".into()));
        }
        Ok(())
    }
}

/// What lowering may consult. No network, no file reads, no drawing state.
pub struct LowerCtx<'a> {
    pub assets: &'a dyn AssetLookup,
    pub caps: &'a Caps,
    pub cancel: &'a CancelFlag,
}

/// What a render request targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderTarget {
    Thumbnail,
    Reference,
    /// Only these objects, to a transparent background, in original coordinates.
    Isolated(Vec<ObjectKey>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderRequest {
    pub unit: UnitKey,
    pub target: RenderTarget,
    /// Longest edge in pixels. Capped by the visuals budget (§4.2).
    pub long_edge: u32,
    /// Clip in unit coordinates, when the target is a region.
    pub clip: Option<RectPt>,
}

/// A rendered picture and the exact transform from unit points to its pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub key: AssetKey,
    pub pixels: [u32; 2],
    pub point_to_pixel: Affine,
    pub renderer: String,
}

/// The adapter contract. Implementations live in format modules (`pptx`, `pdf`, `xlsx`, §11
/// readers). All three operations are bounded by `ReadCtx`.
pub trait Reader: Send + Sync {
    fn probe(&self, src: &Snapshot, cx: &ReadCtx) -> Result<Manifest, Fault>;
    fn extract(&self, src: &Snapshot, unit: &UnitSpec, cx: &ReadCtx) -> Result<UnitIR, Fault>;
    fn render(&self, src: &Snapshot, req: &RenderRequest, cx: &ReadCtx) -> Result<Rendered, Fault>;
}

/// One native element a unit produced, with its provisional id. Final ids are assigned by `plan`.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceMapEntry {
    pub object: ObjectKey,
    /// Provisional element ids, in creation order.
    pub elements: Vec<String>,
}

/// The fidelity of one source leaf in one unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeafEntry {
    pub unit: UnitKey,
    pub object: ObjectKey,
    pub status: Fidelity,
}

/// One unit lowered to native elements. Everything here is local: provisional ids, world size.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalUnit {
    pub key: UnitKey,
    pub ordinal: u32,
    pub label: String,
    /// World size in units (96 per inch), from the source extent.
    pub world: [f64; 2],
    pub elements: Vec<Element>,
    /// Assets the elements reference. Each must be staged before publish.
    pub assets: Vec<AssetKey>,
    pub source_map: Vec<SourceMapEntry>,
    pub ledger: Vec<LeafEntry>,
    pub issues: Vec<Issue>,
    pub notes: Option<String>,
}

/// The drawing an import lands in, frozen for one plan.
#[derive(Clone, Debug)]
pub struct BaseSnapshot {
    pub identity: String,
    pub revision: u64,
    /// Canonical content digest, excluding the viewport.
    pub digest: String,
    pub document: Arc<Document>,
    /// Presentation mode is on: scenes shown by default.
    pub presentation: bool,
    /// Seed for fresh identifiers, mixed with the job nonce.
    pub allocator_seed: [u8; 16],
}

/// Editor limits the import must respect. Defaults match the live validators; tightening is always
/// allowed, loosening is never done here.
#[derive(Clone, Debug, PartialEq)]
pub struct HostLimits {
    pub max_elements: usize,
    pub max_coord: f64,
    pub max_id_bytes: usize,
    pub max_label_bytes: usize,
    pub max_notes_chars: usize,
    pub max_document_bytes: u64,
    pub max_embedded_bytes: u64,
    pub max_asset_bytes: u64,
    pub read_only: bool,
    pub collaborating: bool,
}

impl Default for HostLimits {
    fn default() -> Self {
        HostLimits {
            max_elements: 10_000,
            max_coord: 1_000_000.0,
            max_id_bytes: 128,
            max_label_bytes: 50_000,
            max_notes_chars: crate::scene::MAX_SCENE_NOTES,
            max_document_bytes: 20 * 1024 * 1024,
            max_embedded_bytes: 256 * 1024 * 1024,
            max_asset_bytes: crate::assets::MAX_BYTES,
            read_only: false,
            collaborating: false,
        }
    }
}

/// How many of each kind a plan adds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub elements: usize,
    pub scenes: usize,
    pub assets: usize,
}

/// The validated outcome: counts, the issues to show, and whether Apply is allowed.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub additions: Counts,
    pub issues: Vec<Issue>,
    pub blocked: bool,
    /// Serialized size of the candidate drawing, in bytes.
    pub document_bytes: u64,
}

/// A frozen import, ready to be validated and applied. Canonical ids and bytes are fixed here.
#[derive(Clone, Debug)]
pub struct PreparedImport {
    pub job: JobId,
    pub generation: u64,
    pub base_identity: String,
    pub base_revision: u64,
    pub base_digest: String,
    pub options: super::types::OptionHashes,
    /// Additions in append order, with final ids.
    pub additions: Vec<Element>,
    /// Final element ids per unit and object, for the source lineage.
    pub source_map: Vec<(UnitKey, ObjectKey, Vec<String>)>,
    pub coverage: Vec<LeafEntry>,
    /// Assets to promote, by content key.
    pub assets: Vec<AssetKey>,
    pub issues: Vec<Issue>,
    /// Bounds of the existing content before and the additions after.
    pub bounds_before: Option<[f32; 4]>,
    pub bounds_after: [f32; 4],
}

/// Lowers one extracted unit to native elements. See [`super::lower`].
pub fn lower(unit: &UnitIR, opts: &ConvertOptions, cx: &LowerCtx) -> Result<LocalUnit, Fault> {
    super::lower::lower(unit, opts, cx)
}

/// Freezes local units into one prepared import. See [`super::plan`].
pub fn plan(
    base: &BaseSnapshot,
    units: &[LocalUnit],
    opts: &PlanOptions,
    job: JobId,
    generation: u64,
) -> Result<PreparedImport, Fault> {
    super::plan::plan(base, units, opts, job, generation)
}

/// Re-checks a prepared import against the live limits. See [`super::publish`].
pub fn validate(
    base: &BaseSnapshot,
    prepared: &PreparedImport,
    limits: &HostLimits,
) -> Result<Report, Fault> {
    super::publish::validate(base, prepared, limits)
}
