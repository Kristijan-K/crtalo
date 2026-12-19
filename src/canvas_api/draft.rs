//! A drawing in progress: strokes accumulate here and leave as one patch.
use super::args::Problems;
use super::geometry::{self, Rect};
use super::{Host, Mode, Picture, Profile, look::Snapshot};
use crate::scene::{Document, Element, Patch, Stage, Store, VERSION, apply_patch, detach_deleted};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Elements one draft may hold. Documents themselves may be larger.
const MAX_ELEMENTS: usize = 5_000;
const MAX_POINTS: usize = 400_000;
const MAX_PATH_BYTES: usize = 4_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    All,
    Only(HashSet<String>),
}

/// What a run may change, checked on every call and again when the app commits.
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    pub add: bool,
    pub edit: Edit,
    /// A part of the canvas the run is confined to: `[left, top, right, bottom]` in world units.
    /// Everything it adds or changes must stay inside, so a request about one corner of the
    /// drawing cannot spill over the rest.
    pub region: Option<[f32; 4]>,
}

impl Default for Scope {
    /// Only additions.
    fn default() -> Self {
        Self {
            add: true,
            edit: Edit::Only(HashSet::new()),
            region: None,
        }
    }
}

/// How far an element may stick out of the region before it counts as outside: strokes have width.
const REGION_SLACK: f32 = 2.0;

/// Whether an edit to a locked element only takes its picture out of trace: the opacity and lock it
/// had before come back and nothing else changes. Tracing is what locks a picture, so this is the
/// one edit a traced picture allows.
///
/// The exception is deliberately narrow. It applies only to a picture, needs exactly one upsert of
/// that same id (a patch with a second upsert can otherwise smuggle in a change after the first one
/// matched), and the resulting element must equal the picture with its saved trace state restored,
/// field for field. Scope, region and deletion checks still run, and every other edit in the patch
/// is checked on its own.
fn untraces(base: &Element, upserts: &[Element], id: &str) -> bool {
    if base.kind != "image" {
        return false;
    }
    let Some(trace) = base.image.as_ref().and_then(|data| data.trace.as_ref()) else {
        return false;
    };
    // Only one upsert of the element itself counts; a delete is never an untrace.
    let mut matches = upserts.iter().filter(|e| e.id == id);
    let Some(next) = matches.next() else {
        return false;
    };
    if matches.next().is_some() {
        return false;
    }
    let mut restored = base.clone();
    restored.style.opacity = trace.opacity;
    restored.locked = trace.locked;
    if let Some(data) = restored.image.as_mut() {
        data.trace = None;
    }
    restored == *next
}

impl Scope {
    pub fn everything() -> Self {
        Self {
            add: true,
            edit: Edit::All,
            region: None,
        }
    }

    /// The same scope, confined to `region` (`[left, top, right, bottom]`).
    pub fn within(mut self, region: Option<[f32; 4]>) -> Self {
        self.region = region;
        self
    }

    /// The same scope, but existing elements may change only if they are in
    /// `ids`. An inspector AI-repair job narrows whatever scope its session
    /// was given to its explicit allowlist with this before committing, so a
    /// repair can never widen its permissions to make a patch pass.
    pub fn restricted_to(mut self, ids: &[String]) -> Self {
        let allowed: HashSet<String> = ids.iter().cloned().collect();
        self.edit = match self.edit {
            Edit::All => Edit::Only(allowed),
            Edit::Only(current) => Edit::Only(current.intersection(&allowed).cloned().collect()),
        };
        self
    }

    /// Whether an element's bounds (`[x, y, w, h]`) lie inside the region, if there is one.
    pub fn allows_bounds(&self, bounds: Rect) -> bool {
        let Some([left, top, right, bottom]) = self.region else {
            return true;
        };
        bounds[0] >= left - REGION_SLACK
            && bounds[1] >= top - REGION_SLACK
            && bounds[0] + bounds[2] <= right + REGION_SLACK
            && bounds[1] + bounds[3] <= bottom + REGION_SLACK
    }

    pub fn may_edit(&self, id: &str) -> bool {
        match &self.edit {
            Edit::All => true,
            Edit::Only(ids) => ids.contains(id),
        }
    }

    /// Whether this scope covers the whole drawing: it may change any element
    /// and is confined to no region. A scope built from a whole-drawing claim
    /// (the editor's `editor_scope`, a live chat's whole claim, a headless
    /// run's) has this shape; a selection, owned-only or region scope never
    /// does, however it was assembled.
    pub fn covers_whole_drawing(&self) -> bool {
        matches!(self.edit, Edit::All) && self.region.is_none()
    }

    /// Whether this scope may change the component library. Masters, tokens
    /// and named styles are drawing-global — no element list or region names
    /// them — so only a whole-drawing scope may change them; a scoped run may
    /// still insert, update or style instances inside its scope, which
    /// changes elements only.
    pub fn allows_library_edits(&self) -> bool {
        self.covers_whole_drawing()
    }

    pub fn check(&self, base: &Document, patch: &Patch) -> Result<(), String> {
        self.check_in(base, None, false, patch)
    }

    /// The same check, with the current document's lock state. A draft may have unlocked an
    /// element its frozen base still has locked; the unlock allows the change that follows it.
    pub fn check_current(
        &self,
        base: &Document,
        current: &Document,
        patch: &Patch,
    ) -> Result<(), String> {
        self.check_in(base, Some(current), false, patch)
    }

    /// The check for a whole run's final patch. Each tool call already refused every change to
    /// a locked element except unlocking it, so a run that unlocked an element and then changed
    /// or deleted it is legitimate. Scope is still enforced.
    fn check_commit(&self, base: &Document, patch: &Patch) -> Result<(), String> {
        self.check_in(base, None, true, patch)
    }

    fn check_in(
        &self,
        base: &Document,
        current: Option<&Document>,
        locked_ok: bool,
        patch: &Patch,
    ) -> Result<(), String> {
        // A library change is drawing-global: no element scope names a master,
        // token or style, so only a whole-drawing scope may carry one. This
        // runs on every check — each tool call, the legacy patch tool and the
        // final commit alike — so no caller can smuggle one past by building
        // the patch itself.
        if patch.library_differs_from(base) && !self.allows_library_edits() {
            return Err(format!(
                "Changing component masters, tokens or named styles needs the whole \
                 drawing; this request is confined: {}",
                self.describe()
            ));
        }
        let existing: HashMap<&str, &Element> =
            base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
        let edits: Vec<&str> = patch
            .delete_ids
            .iter()
            .map(String::as_str)
            .chain(patch.upsert_elements.iter().map(|e| e.id.as_str()))
            .collect();
        // The unlocked ids of the current document, built once and only when a locked
        // element is among the edits: the check used to rescan the document per edit.
        let current_unlocked: HashSet<&str> = match current {
            Some(cur)
                if edits
                    .iter()
                    .any(|id| existing.get(id).is_some_and(|e| e.locked)) =>
            {
                cur.elements
                    .iter()
                    .filter(|e| !e.locked)
                    .map(|e| e.id.as_str())
                    .collect()
            }
            _ => HashSet::new(),
        };
        let deletes: HashSet<&str> = patch.delete_ids.iter().map(String::as_str).collect();
        for id in edits {
            match existing.get(id) {
                Some(e) if !self.may_edit(id) => {
                    return Err(format!(
                        "{} is outside what this request may change: {}",
                        e.id,
                        self.describe()
                    ));
                }
                // Unlocking is a change a locked element accepts, and only when the request's
                // scope already covers it. A traced picture may also be untraced: that restores
                // the lock and opacity it had before tracing. Deleting a locked element, or any
                // other edit, needs a separate unlock call first.
                Some(e)
                    if e.locked
                        && !locked_ok
                        && !current_unlocked.contains(id)
                        && !patch
                            .upsert_elements
                            .iter()
                            .find(|u| u.id == e.id)
                            .is_some_and(|next| unlocks_only(e, next))
                        && (deletes.contains(id) || !untraces(e, &patch.upsert_elements, id)) =>
                {
                    return Err(format!("{} is locked", e.id));
                }
                Some(_) => {}
                None if !self.add => {
                    return Err(format!(
                        "New elements are not allowed here: {}",
                        self.describe()
                    ));
                }
                None => {}
            }
        }
        self.check_region(base, patch)
    }

    /// Every added or changed element must lie inside the region, measured in `document`.
    fn check_region(&self, document: &Document, patch: &Patch) -> Result<(), String> {
        if self.region.is_none() {
            return Ok(());
        }
        // One index for the whole patch instead of one per element.
        let index = crate::geometry::Index::new(document);
        for e in &patch.upsert_elements {
            if !self.allows_bounds(geometry::element_bounds_with(&index, e)) {
                return Err(format!(
                    "{} reaches outside the region this request is confined to: {}",
                    e.id,
                    self.describe()
                ));
            }
        }
        Ok(())
    }

    /// The document after the patch. Nothing is changed when the patch breaks the scope.
    pub fn apply(&self, base: &Document, patch: &Patch) -> Result<Document, String> {
        self.apply_with(base, patch, false)
    }

    #[cfg(test)]
    fn apply_commit(&self, base: &Document, patch: &Patch) -> Result<Document, String> {
        self.apply_with(base, patch, true)
    }

    fn apply_with(&self, base: &Document, patch: &Patch, commit: bool) -> Result<Document, String> {
        if commit {
            self.check_commit(base, patch)?;
        } else {
            self.check(base, patch)?;
        }
        let mut next = apply_patch(base, patch, &[], false)?;
        if next != *base {
            next.version = next.version.max(VERSION);
        }
        Ok(next)
    }

    /// Commits a whole run as one undoable change, refusing a canvas that moved on meanwhile.
    /// Test-only: the app commits with `commit_rebased`, which accepts unrelated edits.
    #[cfg(test)]
    pub fn commit(&self, store: &mut Store, patch: &Patch) -> Result<bool, String> {
        if patch.base_revision != store.revision {
            return Err("Canvas changed while AI was working".into());
        }
        // The existing Store patch path is equivalent once scope and locks are checked;
        // older documents still need the v2 upgrade performed by apply().
        if store.document.version >= VERSION {
            self.check_commit(&store.document, patch)?;
            store.patch(patch, &[], false)
        } else {
            let next = self.apply_commit(&store.document, patch)?;
            store.commit(next)
        }
    }

    /// Commits a run's patch drawn against `base`, the frozen document the run started from, onto
    /// the current store. Scope and locks are checked against `base`, the region against where
    /// elements are now, and the store then takes only the elements the patch touches as they were
    /// in `base`: see Store::patch_rebased. A patch that changes or rests on the component
    /// library additionally needs this scope to cover the whole drawing, and lands only if the
    /// library in the store is still `base`'s. Returns whether anything changed.
    pub fn commit_rebased(
        &self,
        store: &mut Store,
        base: &Document,
        patch: &Patch,
    ) -> Result<bool, String> {
        self.check_commit(base, patch)?;
        self.check_region(&store.document, patch)?;
        super::auto_recompute::commit_rebased(self, store, base, patch)
    }

    pub fn describe(&self) -> String {
        let base = self.describe_ids();
        match self.region {
            Some([l, t, r, b]) => format!(
                "{base}, only inside the region [{:.0},{:.0},{:.0},{:.0}]",
                l,
                t,
                r - l,
                b - t
            ),
            None => base,
        }
    }

    fn describe_ids(&self) -> String {
        match (&self.edit, self.add) {
            (Edit::All, true) => "add, change and delete anything".into(),
            (Edit::All, false) => "change and delete existing elements".into(),
            (Edit::Only(ids), true) if ids.is_empty() => {
                "add new elements; leave existing ones alone".into()
            }
            (Edit::Only(ids), true) => format!(
                "add new elements and change the {} selected or own ones",
                ids.len()
            ),
            (Edit::Only(ids), false) => format!("change only the {} selected elements", ids.len()),
        }
    }
}

/// Whether `next` is `base` with nothing changed but its lock, now off. This is the only way a
/// locked element may appear in a patch.
fn unlocks_only(base: &Element, next: &Element) -> bool {
    // A traced picture's lock belongs to the trace; only `untraces` may undo it.
    if !base.locked || next.locked || base.image.as_ref().is_some_and(|i| i.trace.is_some()) {
        return false;
    }
    let mut unlocked = base.clone();
    unlocked.locked = false;
    unlocked == *next
}

/// The first locked element a patch would delete or change in anything but its lock.
fn patch_locked(document: &Document, deletes: &[String], upserts: &[Element]) -> Option<String> {
    // One index for the whole check: it used to scan the document once per edit.
    let by_id: HashMap<&str, &Element> = document
        .elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    if let Some(id) = deletes
        .iter()
        .find(|id| by_id.get(id.as_str()).is_some_and(|e| e.locked))
    {
        return Some(id.clone());
    }
    upserts
        .iter()
        .find(|next| {
            by_id.get(next.id.as_str()).is_some_and(|current| {
                current.locked
                    && *current != *next
                    && !unlocks_only(current, next)
                    && !untraces(current, upserts, &current.id)
            })
        })
        .map(|e| e.id.clone())
}

/// One accepted tool call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    /// Added or changed elements, in drawing order.
    pub elements: Vec<Element>,
    pub removed: Vec<String>,
    pub stage: Option<Stage>,
}

#[derive(Clone, Debug)]
pub struct Draft {
    /// The frozen scene this run started from, shared with `document` until the first
    /// accepted change replaces `document`: [`Draft::new`] copies no document, a script
    /// rebase ([`Draft::rebase`]) copies none either, and cloning a draft shares both.
    pub base: Arc<Document>,
    pub document: Arc<Document>,
    /// Editor and live: the revision of the base. Headless: the current revision.
    pub revision: u64,
    pub profile: Profile,
    pub mode: Mode,
    pub scope: Scope,
    /// The page, or what the person can see.
    pub canvas: Rect,
    pub dark: bool,
    pub paper: Option<String>,
    /// What was asked for, used to check colours.
    pub brief: String,
    pub selection: Vec<String>,
    pub pointer: Option<[f32; 2]>,
    /// Frames of the pictures attached to the request.
    pub snapshot: Option<Snapshot>,
    /// Those pictures, main first.
    pub attached: Arc<Vec<Picture>>,
    /// Whether the model can see pictures.
    pub vision: bool,
    /// Folders holding the images this drawing uses.
    pub assets: Vec<PathBuf>,
    /// Separates this draft's groups and IDs from everything else on a shared canvas.
    pub prefix: String,
    pub stage: Option<Stage>,
    pub looks: u32,
    pub strokes_since_look: u32,
    pub steps: u64,
    pub finished: Option<String>,
    pub(super) asked_to_look: bool,
    /// The accepted legacy patch and its operation.
    pub receipt: Option<Patch>,
    /// Original arguments, so an idempotent retry is stable even after later staged edits.
    pub receipt_source: Option<serde_json::Value>,
    /// Live drawings only: the claim the window granted, for get_state.
    pub claims: Option<super::live::ClaimView>,
    /// The checklist saved with the drawing (`canvas.spec.set`), which `finish` checks. Headless
    /// drawings load it from their sidecar and save it in the script transaction; scoped runs
    /// keep it for the job. None when no checklist is saved.
    pub spec: Option<serde_json::Value>,
    next: u32,
    /// The document from before the first accepted change of the current tool call:
    /// `accept` moves the old document here instead of `call` cloning the whole draft
    /// for rollback. Empty between calls.
    undo_document: Option<Arc<Document>>,
    /// Whether `document` is known to pass `Document::validate`. Set by the first
    /// successful `accept`, which fully validates; later accepts may then validate only
    /// the elements they change. Cleared again when the element list's shape (length
    /// and allocation) no longer matches the validated one, which is how a direct
    /// push into `document` between calls is noticed.
    validated: bool,
    validated_len: usize,
    validated_ptr: usize,
    /// Arrow bounds remembered between the refreshes of one draft (receipts, queries,
    /// checks), dropped for everything an accepted change touches. See `bounds_with`.
    bounds_cache: RefCell<BoundsCache>,
}

/// How many arrow bounds are remembered at once; the store is emptied when full, the same
/// bound the ink cache in `geometry` keeps.
const BOUNDS_CACHE_LIMIT: usize = 16_384;

#[derive(Clone, Debug, Default)]
struct BoundsCache {
    entries: HashMap<String, Rect>,
    /// (element count, elements allocation, document allocation) the entries were
    /// computed against. A document changed behind the draft's back (a direct push,
    /// say) changes the shape and drops the entries, as the validated fingerprint does.
    shape: (usize, usize, usize),
}

/// The small fields of a draft saved by [`Draft::checkpoint`].
pub(crate) struct Checkpoint {
    revision: u64,
    profile: Profile,
    mode: Mode,
    scope: Scope,
    canvas: Rect,
    dark: bool,
    paper: Option<String>,
    brief: String,
    selection: Vec<String>,
    pointer: Option<[f32; 2]>,
    attached: Arc<Vec<Picture>>,
    vision: bool,
    assets: Vec<PathBuf>,
    prefix: String,
    stage: Option<Stage>,
    looks: u32,
    strokes_since_look: u32,
    steps: u64,
    finished: Option<String>,
    asked_to_look: bool,
    receipt: Option<Patch>,
    receipt_source: Option<serde_json::Value>,
    claims: Option<super::live::ClaimView>,
    next: u32,
    validated: bool,
    validated_len: usize,
    validated_ptr: usize,
    /// A stash an earlier direct `accept` left behind, dropped with the checkpoint.
    discarded: Option<Arc<Document>>,
}

impl Draft {
    pub fn new(document: Document, revision: u64, profile: Profile, mode: Mode) -> Self {
        let prefix = match profile {
            Profile::Headless => "s".to_owned(),
            _ => format!("a{}", &uuid::Uuid::new_v4().simple().to_string()[..5]),
        };
        let shared = Arc::new(document);
        Self {
            base: shared.clone(),
            document: shared,
            revision,
            profile,
            mode,
            scope: if profile == Profile::Headless {
                Scope::everything()
            } else {
                Scope::default()
            },
            canvas: crate::export::spec::default_page(),
            dark: false,
            paper: None,
            brief: String::new(),
            selection: Vec::new(),
            pointer: None,
            snapshot: None,
            attached: Arc::new(Vec::new()),
            vision: true,
            assets: Vec::new(),
            prefix,
            stage: None,
            looks: 0,
            strokes_since_look: 0,
            steps: 0,
            finished: None,
            asked_to_look: false,
            receipt: None,
            receipt_source: None,
            claims: None,
            spec: None,
            next: 0,
            undo_document: None,
            validated: false,
            validated_len: 0,
            validated_ptr: 0,
            bounds_cache: RefCell::new(BoundsCache::default()),
        }
    }

    pub fn changed(&self) -> bool {
        self.document != self.base
    }

    /// The one copy a mutating tool makes: the next document, to change and `accept`.
    /// Everything else (the base, a draft clone, a script rebase) shares snapshots.
    pub fn stage(&self) -> Document {
        (*self.document).clone()
    }

    /// The document itself, for the rare change that is not a tool staging a next
    /// document (a page's paper on reopen, a test's setup). Copy-on-write: the shared
    /// snapshot is cloned first when it is still shared, so the base never changes.
    /// Element changes belong in `accept`, which tracks exactly what they touch.
    pub(crate) fn document_mut(&mut self) -> &mut Document {
        Arc::make_mut(&mut self.document)
    }

    /// Makes the current document the new base, sharing the snapshot instead of copying
    /// it. The script engine rebases between its inner calls, so a deleted id is free
    /// again for the next one; the drawing itself does not change, so remembered arrow
    /// bounds stay valid.
    pub(crate) fn rebase(&mut self) {
        self.base = self.document.clone();
    }

    /// The shape fingerprint of the current document: (elements, their allocation, the
    /// shared snapshot's allocation). A change made through `accept` is tracked exactly;
    /// one made behind the draft's back is caught when it changes the list's shape.
    fn document_shape(&self) -> (usize, usize, usize) {
        (
            self.document.elements.len(),
            self.document.elements.as_ptr() as usize,
            Arc::as_ptr(&self.document) as usize,
        )
    }

    /// The bounds of an element as [`geometry::element_bounds_with`] reports them, with
    /// one shared `index`. An arrow's bounds route between its bound shapes, so they are
    /// remembered (bounded by `BOUNDS_CACHE_LIMIT`) and reused by the next receipt,
    /// query or check; every other kind's bounds are its own box, read directly.
    /// `accept` drops the entry of every element its change can reach (see
    /// `invalidate_bounds`), and a rollback drops all of them.
    pub fn bounds_with(&self, index: &crate::geometry::Index, e: &Element) -> Rect {
        if e.kind != "arrow" {
            return geometry::element_bounds_with(index, e);
        }
        let shape = self.document_shape();
        {
            let mut cache = self.bounds_cache.borrow_mut();
            if cache.shape != shape {
                cache.entries.clear();
                cache.shape = shape;
            }
            if let Some(found) = cache.entries.get(&e.id) {
                return *found;
            }
        }
        let found = geometry::element_bounds_with(index, e);
        let mut cache = self.bounds_cache.borrow_mut();
        if cache.shape == shape {
            if cache.entries.len() >= BOUNDS_CACHE_LIMIT {
                cache.entries.clear();
            }
            cache.entries.insert(e.id.clone(), found);
        }
        found
    }

    /// Drops remembered bounds `seed` can reach: the changed and removed elements, every
    /// arrow bound to one of them, every element in a changed parent, and every element
    /// bound to a changed chart that reads its rows from a changed table. Reaching is
    /// transitive (a chart changed through its table takes its arrows with it), so the
    /// walk repeats until nothing new is reached. Unreached entries were computed from
    /// inputs this change did not touch, so they stay.
    fn invalidate_bounds(&self, seed: &[String]) {
        let shape = self.document_shape();
        let elements = &self.document.elements;
        let mut cache = self.bounds_cache.borrow_mut();
        if cache.entries.is_empty() {
            cache.shape = shape;
            return;
        }
        let mut dirty: HashSet<&str> = seed.iter().map(String::as_str).collect();
        loop {
            let mut grew = false;
            for e in elements.iter() {
                if dirty.contains(e.id.as_str()) {
                    continue;
                }
                let bound = e.bindings.as_ref().is_some_and(|b| {
                    [&b.start_id, &b.end_id]
                        .into_iter()
                        .flatten()
                        .any(|t| dirty.contains(t.as_str()))
                });
                let housed = e.parent.as_deref().is_some_and(|p| dirty.contains(p));
                let linked = e.kind == "chart"
                    && crate::chart_source::linked_table(e)
                        .is_some_and(|t| dirty.contains(t.as_str()));
                if bound || housed || linked {
                    dirty.insert(e.id.as_str());
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        cache.entries.retain(|id, _| !dirty.contains(id.as_str()));
        cache.shape = shape;
    }

    /// Saves everything one tool call may change, except the documents: `accept` moves
    /// the pre-call document into `undo_document`, so a failed call rolls back by moving
    /// documents back instead of having cloned the whole draft (both documents, every
    /// element) before the call ran. Read-only calls pay only these small fields.
    pub(crate) fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint {
            revision: self.revision,
            profile: self.profile,
            mode: self.mode,
            scope: self.scope.clone(),
            canvas: self.canvas,
            dark: self.dark,
            paper: self.paper.clone(),
            brief: self.brief.clone(),
            selection: self.selection.clone(),
            pointer: self.pointer,
            attached: self.attached.clone(),
            vision: self.vision,
            assets: self.assets.clone(),
            prefix: self.prefix.clone(),
            stage: self.stage,
            looks: self.looks,
            strokes_since_look: self.strokes_since_look,
            steps: self.steps,
            finished: self.finished.clone(),
            asked_to_look: self.asked_to_look,
            receipt: self.receipt.clone(),
            receipt_source: self.receipt_source.clone(),
            claims: self.claims.clone(),
            next: self.next,
            validated: self.validated,
            validated_len: self.validated_len,
            validated_ptr: self.validated_ptr,
            discarded: self.undo_document.take(),
        }
    }

    /// Undoes a failed call from its checkpoint. `base` is not restored: only the script
    /// engine resets it, between calls, and that engine rolls the whole draft back itself.
    pub(crate) fn rollback(&mut self, checkpoint: Checkpoint) {
        drop(checkpoint.discarded);
        if let Some(previous) = self.undo_document.take() {
            self.document = previous;
        }
        self.revision = checkpoint.revision;
        self.profile = checkpoint.profile;
        self.mode = checkpoint.mode;
        self.scope = checkpoint.scope;
        self.canvas = checkpoint.canvas;
        self.dark = checkpoint.dark;
        self.paper = checkpoint.paper;
        self.brief = checkpoint.brief;
        self.selection = checkpoint.selection;
        self.pointer = checkpoint.pointer;
        self.attached = checkpoint.attached;
        self.vision = checkpoint.vision;
        self.assets = checkpoint.assets;
        self.prefix = checkpoint.prefix;
        self.stage = checkpoint.stage;
        self.looks = checkpoint.looks;
        self.strokes_since_look = checkpoint.strokes_since_look;
        self.steps = checkpoint.steps;
        self.finished = checkpoint.finished;
        self.asked_to_look = checkpoint.asked_to_look;
        self.receipt = checkpoint.receipt;
        self.receipt_source = checkpoint.receipt_source;
        self.claims = checkpoint.claims;
        self.next = checkpoint.next;
        self.validated = checkpoint.validated;
        self.validated_len = checkpoint.validated_len;
        self.validated_ptr = checkpoint.validated_ptr;
        // Bounds remembered during the failed call were computed against documents it
        // has now undone; none of them may be served for the restored one.
        self.bounds_cache.borrow_mut().entries.clear();
    }

    /// Keeps a successful call's changes and releases the stashed pre-call document.
    pub(crate) fn commit_checkpoint(&mut self, _checkpoint: Checkpoint) {
        self.undo_document = None;
    }

    /// Everything drawn so far as one patch, or None when nothing changed.
    /// A change to the component library alone is a patch too: the sections
    /// that differ from the base ride along (an emptied section as Some of an
    /// empty list), and the sections that do not are left None, so applying
    /// the patch to the base gives this document — elements and library alike.
    pub fn patch(&self, summary: &str) -> Option<Patch> {
        let (delete_ids, upsert_elements) = diff(&self.base, &self.document);
        let (components, tokens, named_styles) = library_sections(&self.base, &self.document);
        // Lineage (a pending merge, a merge recorded) travels as a patch section, so a run that changes only it is saved.
        let lineage = (self.base.meta.lineage != self.document.meta.lineage)
            .then(|| self.document.meta.lineage.clone().unwrap_or_default());
        if delete_ids.is_empty()
            && upsert_elements.is_empty()
            && components.is_none()
            && tokens.is_none()
            && named_styles.is_none()
            && lineage.is_none()
        {
            return None;
        }
        let summary: String = self
            .finished
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(summary)
            .chars()
            .take(400)
            .collect();
        Some(Patch {
            base_revision: self.revision,
            operation_id: self
                .receipt
                .as_ref()
                .map_or_else(|| self.prefix.clone(), |p| p.operation_id.clone()),
            summary,
            delete_ids,
            upsert_elements,
            components,
            tokens,
            named_styles,
            lineage,
        })
    }

    /// Elements this draft added, in drawing order.
    pub fn added(&self) -> impl Iterator<Item = &Element> {
        let old: HashSet<&str> = if self.profile == Profile::Headless {
            HashSet::new()
        } else {
            self.base.elements.iter().map(|e| e.id.as_str()).collect()
        };
        self.document
            .elements
            .iter()
            .filter(move |e| !old.contains(e.id.as_str()))
    }

    /// Whether the element was there before this draft, so its place in the order is fixed.
    pub fn is_fixed(&self, id: &str) -> bool {
        self.profile != Profile::Headless && self.base.elements.iter().any(|e| e.id == id)
    }

    pub fn may_edit(&self, id: &str) -> bool {
        !self.is_fixed(id) || self.scope.may_edit(id)
    }

    pub fn element(&self, id: &str) -> Option<&Element> {
        self.document.elements.iter().find(|e| e.id == id)
    }

    pub fn taken(&self, id: &str) -> bool {
        self.element(id).is_some() || self.base.elements.iter().any(|e| e.id == id)
    }

    /// Whether a stored group name is used by an element here or in the base drawing.
    pub fn group_taken(&self, stored: &str) -> bool {
        let used = |e: &Element| e.group.as_deref() == Some(stored);
        self.document.elements.iter().any(used) || self.base.elements.iter().any(used)
    }

    /// Whether the drawing this one was copied from (or merged with) had this element id. Ids are never
    /// reused within a lineage, so a deleted element's id is not given to a new one.
    fn in_lineage(&self, id: &str) -> bool {
        self.document
            .meta
            .lineage
            .as_ref()
            .and_then(|l| l.base.as_ref())
            .is_some_and(|m| m.elements.contains_key(id))
    }

    pub fn new_id(&mut self) -> String {
        loop {
            self.next += 1;
            let id = if self.profile == Profile::Headless {
                format!("{}{}", self.prefix, self.next)
            } else {
                format!("{}-{}", self.prefix, self.next)
            };
            // A group's name is stored in the same word as an element id, so a name a group already
            // holds is not free for an element either.
            if !self.taken(&id) && !self.group_taken(&id) && !self.in_lineage(&id) {
                return id;
            }
        }
    }

    /// Reserve `count` fresh element ids in one pass over the document, avoiding every
    /// id and group name in use here and in the base, plus `also_taken` (the explicit ids
    /// of the same batch). Generating ids one by one rescanned both documents per id.
    pub fn reserve_ids(&mut self, count: usize, also_taken: &[String]) -> Vec<String> {
        if count == 0 {
            return Vec::new();
        }
        let mut taken: HashSet<&str> = HashSet::new();
        for e in self
            .document
            .elements
            .iter()
            .chain(self.base.elements.iter())
        {
            taken.insert(e.id.as_str());
            if let Some(group) = e.group.as_deref() {
                taken.insert(group);
            }
        }
        for id in also_taken {
            taken.insert(id.as_str());
        }
        if let Some(manifest) = self
            .document
            .meta
            .lineage
            .as_ref()
            .and_then(|l| l.base.as_ref())
        {
            taken.extend(manifest.elements.keys().map(String::as_str));
        }
        let mut made = Vec::with_capacity(count);
        while made.len() < count {
            self.next += 1;
            let id = if self.profile == Profile::Headless {
                format!("{}{}", self.prefix, self.next)
            } else {
                format!("{}-{}", self.prefix, self.next)
            };
            if !taken.contains(id.as_str()) {
                made.push(id);
            }
        }
        made
    }

    /// A fresh group name in its stored form, for a group made by the tools. It is `label` and a
    /// new id, and is free as an element id and as a group name.
    pub fn new_group(&mut self, label: &str) -> String {
        loop {
            let name = format!("{label}{}", self.new_id());
            let stored = self.group(&name);
            if !self.taken(&name) && !self.taken(&stored) && !self.group_taken(&stored) {
                return stored;
            }
        }
    }

    /// The stored form of a group name. On a shared canvas names are kept apart from other groups.
    pub fn group(&self, name: &str) -> String {
        let exists = |id: &str| {
            self.document
                .elements
                .iter()
                .any(|e| e.group.as_deref() == Some(id))
        };
        if self.profile == Profile::Headless || (name.contains(':') && exists(name)) {
            return name.to_owned();
        }
        format!("{}:{}", self.prefix, name.trim_start_matches(':'))
    }

    /// The name a model knows a group by.
    pub fn group_name<'a>(&self, stored: &'a str) -> &'a str {
        stored
            .strip_prefix(&self.prefix)
            .and_then(|rest| rest.strip_prefix(':'))
            .unwrap_or(stored)
    }

    /// Element IDs for a list of IDs and group names.
    pub fn resolve(&self, names: &[String], path: &str, problems: &mut Problems) -> Vec<String> {
        // One pass builds the id and group indexes for the whole list; resolving each
        // name used to rescan the document several times over.
        let mut by_id: HashMap<&str, usize> = HashMap::new();
        let mut by_group: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, e) in self.document.elements.iter().enumerate() {
            by_id.insert(e.id.as_str(), i);
            if let Some(group) = e.group.as_deref() {
                by_group.entry(group).or_default().push(i);
            }
        }
        let mut known_hint: Option<Vec<&str>> = None;
        let mut out: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (i, name) in names.iter().enumerate() {
            // `group(name)` without its scan: the preferred stored form of the name.
            let group: String = if self.profile == Profile::Headless
                || (name.contains(':') && by_group.contains_key(name.as_str()))
            {
                name.clone()
            } else {
                format!("{}:{}", self.prefix, name.trim_start_matches(':'))
            };
            let preferred_exists = by_group.contains_key(group.as_str());
            let found: Vec<String> = if by_id.contains_key(name.as_str()) {
                vec![name.clone()]
            } else {
                let primary: &[usize] = by_group
                    .get(group.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let fallback: &[usize] = if !preferred_exists && group != *name {
                    by_group
                        .get(name.as_str())
                        .map(Vec::as_slice)
                        .unwrap_or(&[])
                } else {
                    &[]
                };
                // Merge the two index lists in document order, as one scan would.
                let mut merged: Vec<String> = Vec::with_capacity(primary.len() + fallback.len());
                let (mut a, mut b) = (0, 0);
                while a < primary.len() || b < fallback.len() {
                    if b >= fallback.len() || (a < primary.len() && primary[a] < fallback[b]) {
                        merged.push(self.document.elements[primary[a]].id.clone());
                        a += 1;
                    } else {
                        merged.push(self.document.elements[fallback[b]].id.clone());
                        b += 1;
                    }
                }
                merged
            };
            if found.is_empty() {
                let known = known_hint.get_or_insert_with(|| {
                    self.document
                        .elements
                        .iter()
                        .flat_map(|e| {
                            std::iter::once(e.id.as_str())
                                .chain(e.group.as_deref().map(|g| self.group_name(g)))
                        })
                        .collect()
                });
                let hint = super::args::closest(name, known.iter().copied())
                    .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
                problems.add(
                    super::args::at(path, i),
                    format!("no element or group named {name:?}{hint}"),
                );
            }
            out.extend(found.into_iter().filter(|id| seen.insert(id.clone())));
        }
        out
    }

    /// Index of the first element that was not already on the canvas when this draft
    /// started. Built as one set lookup per element instead of a base scan per element.
    fn first_new_index(&self, elements: &[Element]) -> usize {
        if self.profile == Profile::Headless {
            return 0;
        }
        let base_ids: HashSet<&str> = self.base.elements.iter().map(|e| e.id.as_str()).collect();
        elements
            .iter()
            .position(|e| !base_ids.contains(e.id.as_str()))
            .unwrap_or(elements.len())
    }

    /// Adds elements on top, or behind a given element where the order may change.
    pub fn insert(
        &self,
        next: &mut Document,
        elements: Vec<Element>,
        before: Option<&str>,
    ) -> bool {
        let first_new = self.first_new_index(&next.elements);
        let wanted = before.and_then(|id| next.elements.iter().position(|e| e.id == id));
        let index = wanted.unwrap_or(next.elements.len()).max(first_new);
        let exact = wanted.is_none_or(|w| w >= first_new);
        next.elements.splice(index..index, elements);
        exact
    }

    /// Adds elements at an index of the document. An index among elements already on the canvas
    /// is raised to the first new element, as `insert` does. Returns whether the index was kept.
    pub fn insert_at(&self, next: &mut Document, elements: Vec<Element>, index: usize) -> bool {
        let first_new = self.first_new_index(&next.elements);
        let at = index.max(first_new).min(next.elements.len());
        next.elements.splice(at..at, elements);
        at == index
    }

    /// Accepts the next state of the drawing, or explains why not.
    pub(super) fn accept(
        &mut self,
        mut next: Document,
        stage: Option<Stage>,
        host: &mut dyn Host,
    ) -> Result<Change, Problems> {
        let refuse = |message: String| Err(Problems::one("drawing", message));
        if next.elements.len() > self.base.elements.len().max(MAX_ELEMENTS) + MAX_ELEMENTS {
            return refuse(format!("a drawing may hold about {MAX_ELEMENTS} elements"));
        }
        if next.elements.iter().map(|e| e.points.len()).sum::<usize>() > MAX_POINTS
            || next
                .elements
                .iter()
                .filter_map(|e| e.d.as_ref())
                .map(String::len)
                .sum::<usize>()
                > MAX_PATH_BYTES
        {
            return refuse("the drawing has too many points; simplify its strokes".into());
        }
        if *self.document == next {
            return Ok(Change::default());
        }
        next.version = VERSION;
        // Smart-grid connectors follow edits (moves, creates, style changes, ERD updates) in
        // the same accepted change, restricted to what this draft's scope may change.
        super::auto_recompute::recompute_for_draft_edit(
            &mut next,
            &self.base,
            &self.document,
            &self.scope,
        );
        // Both diffs up front (they change nothing): against the base for the patch the
        // run will commit, against the current document for the change being accepted.
        // The second also names every element whose stored form changed, which is what
        // incremental validation and the name-clash check below are allowed to look at.
        let (delete_ids, upsert_elements, _) = diff_internal(&self.base, &next);
        let (removed, elements, raw_changed) = diff_internal(&self.document, &next);
        // Validation. The first accepted change of a draft validates the whole document;
        // later ones validate only the changed elements, the header and the bindings,
        // because unchanged elements of a valid document stay valid. Anything the proof
        // does not cover (a binding to a deleted element, a document changed behind this
        // draft's back) falls back to the full validation.
        let shape = (
            self.document.elements.len(),
            self.document.elements.as_ptr() as usize,
        );
        let incremental = self.validated && shape == (self.validated_len, self.validated_ptr);
        if incremental {
            // Component masters, tokens and named styles live outside the element list
            // the diff looks at, so a change to any of them is outside this proof.
            let library_changed = self.document.components != next.components
                || self.document.tokens != next.tokens
                || self.document.named_styles != next.named_styles;
            match validate_incremental(&next, &raw_changed, &removed, library_changed) {
                Ok(()) => {}
                Err(Incremental::Fallback) => {
                    if let Err(e) = next.validate() {
                        return refuse(e);
                    }
                }
                Err(Incremental::Invalid(e)) => return refuse(e),
            }
        } else if let Err(e) = next.validate() {
            return refuse(e);
        }
        // An element id and a group name are looked up by the same word, so one name cannot be both.
        // Only a clash this change makes is refused; one a drawing already had is left alone.
        // Only a changed element's id or group can make a new clash, so only those names
        // are checked. Every new clash is named at once, so one fix clears them all.
        let old_ids: HashSet<&str> = self
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        let old_groups: HashSet<&str> = self
            .document
            .elements
            .iter()
            .filter_map(|e| e.group.as_deref())
            .collect();
        let next_ids: HashSet<&str> = next.elements.iter().map(|e| e.id.as_str()).collect();
        let next_groups: HashSet<&str> = next
            .elements
            .iter()
            .filter_map(|e| e.group.as_deref())
            .collect();
        let mut candidates: Vec<&str> = Vec::new();
        for &i in &raw_changed {
            candidates.push(next.elements[i].id.as_str());
            if let Some(group) = next.elements[i].group.as_deref() {
                candidates.push(group);
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        let clashes: Vec<String> = candidates
            .into_iter()
            .filter(|name| {
                next_ids.contains(name)
                    && next_groups.contains(name)
                    && !(old_ids.contains(name) && old_groups.contains(name))
            })
            .map(|name| format!("{name:?}"))
            .collect();
        match clashes.as_slice() {
            [] => {}
            [name] => {
                return refuse(format!(
                    "{name} would be both an element id and a group name; give the element or the group another name"
                ));
            }
            names => {
                return refuse(format!(
                    "{} would each be both an element id and a group name; give those elements or groups other names",
                    names.join(", ")
                ));
            }
        }
        // A lock set during this draft protects the element as much as one the person set
        // before it. Unlocking is the one change it accepts.
        if let Some(id) = patch_locked(&self.document, &delete_ids, &upsert_elements) {
            return refuse(format!("{id} is locked"));
        }
        let (components, tokens, named_styles) = library_sections(&self.base, &next);
        let patch = Patch {
            base_revision: self.revision,
            operation_id: self.prefix.clone(),
            summary: String::new(),
            delete_ids,
            upsert_elements,
            components,
            tokens,
            named_styles,
            lineage: None,
        };
        if let Err(e) = self.scope.check_current(&self.base, &self.document, &patch) {
            return refuse(e);
        }
        // The elements this change touches, by id: what remembered arrow bounds it must
        // drop (see `invalidate_bounds`). Named before `next` moves into the draft.
        let dirty: Vec<String> = {
            let mut ids: Vec<String> = removed.clone();
            ids.extend(raw_changed.iter().map(|&i| next.elements[i].id.clone()));
            ids
        };
        let change = Change {
            elements,
            removed,
            stage,
        };
        // Move the old document into the rollback slot instead of dropping it, so a
        // failed call can put it back without having cloned anything. A second accepted
        // change in the same call drops the intermediate document instead.
        let previous = std::mem::replace(&mut self.document, Arc::new(next));
        if self.undo_document.is_none() {
            self.undo_document = Some(previous);
        }
        self.validated = true;
        self.validated_len = self.document.elements.len();
        self.validated_ptr = self.document.elements.as_ptr() as usize;
        self.invalidate_bounds(&dirty);
        self.steps += 1;
        self.strokes_since_look += change.elements.len() as u32;
        if stage.is_some() {
            self.stage = stage;
        }
        if self.profile == Profile::Headless {
            self.revision += 1;
        }
        host.strokes_added(&change);
        Ok(change)
    }

    pub fn counts(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for e in self.added() {
            let key = e.stage.map_or("other", Stage::name);
            *counts.entry(key.to_owned()).or_default() += 1;
        }
        counts
    }

    /// How much of the canvas the drawing uses: the larger of its share of the canvas width and of
    /// its height, so a long low drawing that spans the page still counts as large. 0 to 1.
    pub fn coverage(&self) -> Option<f32> {
        let index = crate::geometry::Index::new(&self.document);
        let b = geometry::union_all(
            self.added()
                .filter(|e| !e.hidden)
                .map(|e| self.bounds_with(&index, e)),
        )?;
        let c = self.canvas;
        if c[2] <= 0.0 || c[3] <= 0.0 {
            return None;
        }
        let across = (b[0] + b[2]).min(c[0] + c[2]) - b[0].max(c[0]);
        let down = (b[1] + b[3]).min(c[1] + c[3]) - b[1].max(c[1]);
        Some((across.max(0.0) / c[2]).max(down.max(0.0) / c[3]).min(1.0))
    }
}

/// The masters, tokens and named styles a patch replaces, each `Some` only where it changed.
type LibrarySections = (
    Option<Vec<crate::components::ComponentMaster>>,
    Option<Vec<crate::components::DesignToken>>,
    Option<Vec<crate::components::NamedStyle>>,
);

/// The library sections of `next` that differ from `base`, each as `Some` of
/// the whole section, or None where the two agree. This is the library half
/// of a patch: an emptied section is Some of an empty list (a real change),
/// an untouched one is None (applying the patch leaves it alone).
fn library_sections(base: &Document, next: &Document) -> LibrarySections {
    (
        (next.components != base.components).then(|| next.components.clone()),
        (next.tokens != base.tokens).then(|| next.tokens.clone()),
        (next.named_styles != base.named_styles).then(|| next.named_styles.clone()),
    )
}

/// Deleted IDs, and new or changed elements in order. Applying it to the first document gives the second.
pub fn diff(base: &Document, next: &Document) -> (Vec<String>, Vec<Element>) {
    let (deleted, changed, _) = diff_internal(base, next);
    (deleted, changed)
}

/// [`diff`], plus the indexes in `next` whose stored form differs from `base` at all.
/// A change that only detaches a connector from a deleted element is raw-changed but is
/// not an edit in the diff, which is what incremental validation needs to distinguish.
fn diff_internal(base: &Document, next: &Document) -> (Vec<String>, Vec<Element>, Vec<usize>) {
    let kept: HashSet<&str> = next.elements.iter().map(|e| e.id.as_str()).collect();
    let old: HashMap<&str, &Element> = base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let deleted: Vec<String> = base
        .elements
        .iter()
        .filter(|e| !kept.contains(e.id.as_str()))
        .map(|e| e.id.clone())
        .collect();
    let gone: HashSet<&str> = deleted.iter().map(String::as_str).collect();
    let mut changed: Vec<Element> = Vec::new();
    let mut raw_changed: Vec<usize> = Vec::new();
    for (i, e) in next.elements.iter().enumerate() {
        match old.get(e.id.as_str()) {
            None => {
                changed.push(e.clone());
                raw_changed.push(i);
            }
            Some(before) if **before == *e => {}
            Some(before) => {
                raw_changed.push(i);
                // Deleting a shape detaches its connectors; that is part of the deletion, not an edit.
                let mut detached = (*before).clone();
                // A chart that cannot keep its rows counts as changed; the patch that deletes it is refused anyway.
                match detach_deleted(base, &mut detached, &gone) {
                    Ok(()) => {
                        if detached != *e {
                            changed.push(e.clone());
                        }
                    }
                    Err(_) => changed.push(e.clone()),
                }
            }
        }
    }
    (deleted, changed, raw_changed)
}

/// Why an incremental validation could not decide: the caller must validate in full.
enum Incremental {
    Fallback,
    Invalid(String),
}

/// Validates `next` given that the document it was diffed from was valid and only the
/// elements at `raw_changed` differ (plus `removed` gone): the header, those elements,
/// duplicate ids among them, and their bindings. Unchanged elements keep their validity;
/// one still bound to a removed element is the one case this cannot prove, so it falls
/// back to a full validation. The same goes for any change to the component library
/// (masters, tokens, named styles) or to an element carrying a component link, a
/// style reference or a named port: `components::validate_components` judges those
/// against the whole document. Error strings match `Document::validate`.
fn validate_incremental(
    next: &Document,
    raw_changed: &[usize],
    removed: &[String],
    library_changed: bool,
) -> Result<(), Incremental> {
    if library_changed {
        return Err(Incremental::Fallback);
    }
    next.validate_header().map_err(Incremental::Invalid)?;
    let mut counts: HashMap<&str, usize> = HashMap::with_capacity(next.elements.len());
    for e in &next.elements {
        *counts.entry(e.id.as_str()).or_default() += 1;
    }
    if counts.len() != next.elements.len() {
        return Err(Incremental::Invalid(
            "Missing, duplicate, or overlong element ID".into(),
        ));
    }
    for &i in raw_changed {
        let e = &next.elements[i];
        if e.id.is_empty()
            || e.id.len() > 128
            || counts.get(e.id.as_str()).copied().unwrap_or(0) > 1
        {
            return Err(Incremental::Invalid(
                "Missing, duplicate, or overlong element ID".into(),
            ));
        }
        next.validate_element(e).map_err(Incremental::Invalid)?;
        // Link shape, params, overrides, style references and port names are checked
        // by components::validate_components, which this proof does not cover.
        if e.component.is_some()
            || e.style_ref.is_some()
            || e.bindings
                .as_ref()
                .is_some_and(|b| b.start_port.is_some() || b.end_port.is_some())
        {
            return Err(Incremental::Fallback);
        }
    }
    let ids: HashSet<&str> = counts.keys().copied().collect();
    for &i in raw_changed {
        next.validate_binding(&next.elements[i], &ids)
            .map_err(Incremental::Invalid)?;
    }
    if !removed.is_empty() {
        let gone: HashSet<&str> = removed.iter().map(String::as_str).collect();
        let changed: HashSet<usize> = raw_changed.iter().copied().collect();
        for (i, e) in next.elements.iter().enumerate() {
            if changed.contains(&i) {
                continue;
            }
            if let Some(binding) = &e.bindings
                && [&binding.start_id, &binding.end_id]
                    .into_iter()
                    .flatten()
                    .any(|t| gone.contains(t.as_str()))
            {
                return Err(Incremental::Fallback);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Recorder, fails, run};
    use super::super::{Mode, Profile, call};
    use super::*;
    use crate::scene::{Bindings, Element};
    use serde_json::json;

    #[test]
    fn an_element_and_a_group_cannot_share_a_name_in_either_order() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        // The element exists, then a group takes its name.
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "fox", "kind": "rect", "at": [0, 0], "box": [50, 50]}]}),
        );
        let message = fails(
            &mut d,
            "draw",
            json!({"group": "fox", "strokes": [{"id": "tail", "points": [[0, 0], [10, 10]]}]}),
        );
        assert!(
            message.contains("both an element id and a group name"),
            "{message}"
        );
        assert!(d.document.elements.iter().all(|e| e.group.is_none()));
        // The group exists, then an element takes its name.
        run(
            &mut d,
            "draw",
            json!({"group": "head", "strokes": [{"id": "ear", "points": [[0, 0], [10, 10]]}]}),
        );
        let message = fails(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "head", "kind": "rect", "at": [0, 0], "box": [50, 50]}]}),
        );
        assert!(
            message.contains("both an element id and a group name"),
            "{message}"
        );
        assert!(d.element("head").is_none());
        // Names that are only one or the other are fine.
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "lamp", "kind": "rect", "at": [0, 0], "box": [50, 50]}]}),
        );
    }

    #[test]
    fn incremental_validation_falls_back_for_component_changes() {
        fn doc_with(e: Element) -> Document {
            let mut doc = Document::default();
            doc.elements.push(e);
            doc
        }
        let plain_doc = || {
            let mut e = Element::new("rect", 100.0, 100.0);
            e.id = "a".into();
            doc_with(e)
        };
        // An ordinary changed shape is decided incrementally.
        assert!(validate_incremental(&plain_doc(), &[0], &[], false).is_ok());
        // Any change to masters, tokens or named styles is outside the proof.
        assert!(matches!(
            validate_incremental(&plain_doc(), &[0], &[], true),
            Err(Incremental::Fallback)
        ));
        // So is a changed element carrying a component link, a style reference,
        // or a binding to a named port.
        let mut linked = plain_doc();
        linked.elements[0].component = Some(crate::components::ComponentLink {
            master_id: "cmp_x".into(),
            template_id: "t".into(),
            root: true,
            params: Default::default(),
            last_derived: None,
            overrides: None,
        });
        assert!(matches!(
            validate_incremental(&linked, &[0], &[], false),
            Err(Incremental::Fallback)
        ));
        let mut styled = plain_doc();
        styled.elements[0].style_ref = Some("sty_x".into());
        assert!(matches!(
            validate_incremental(&styled, &[0], &[], false),
            Err(Incremental::Fallback)
        ));
        let mut ported = plain_doc();
        ported.elements[0].bindings = Some(Bindings {
            start_id: Some("a".into()),
            start_port: Some("right".into()),
            ..Bindings::default()
        });
        assert!(matches!(
            validate_incremental(&ported, &[0], &[], false),
            Err(Incremental::Fallback)
        ));
    }

    #[test]
    fn every_new_name_clash_is_named_in_one_refusal() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let message = fails(
            &mut d,
            "draw",
            json!({"strokes": [
                {"id": "sky", "group": "sky", "points": [[0, 0], [10, 10]]},
                {"id": "ground", "group": "ground", "points": [[0, 20], [10, 30]]}
            ]}),
        );
        assert!(
            message.contains("\\\"sky\\\"") && message.contains("\\\"ground\\\""),
            "{message}"
        );
        assert!(d.document.elements.is_empty());
    }

    fn editor(document: Document, mode: Mode, selection: &[&str]) -> Draft {
        let selection: Vec<String> = selection.iter().map(|s| (*s).to_owned()).collect();
        let mut draft = Draft::new(document, 7, Profile::Editor, mode);
        draft.scope = mode.scope(&selection, &[]);
        draft.selection = selection;
        draft
    }

    fn two_boxes() -> Document {
        let mut doc = Document::default();
        for (id, x) in [("a", 100.0), ("b", 400.0)] {
            let mut e = Element::new("rect", x, 100.0);
            e.id = id.into();
            doc.elements.push(e);
        }
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "ab".into();
        arrow.points = vec![[0.0, 0.0], [200.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        doc
    }

    #[test]
    fn many_calls_commit_as_one_undo_step() {
        let base = two_boxes();
        let mut store = Store::new(base.clone()).unwrap();
        store.revision = 7;
        let mut draft = editor(base.clone(), Mode::Draw, &[]);
        run(
            &mut draft,
            "draw",
            json!({"stage":"contour","group":"fox","strokes":[{"d":"M100 300 Q300 100 500 300"},{"points":[[1,2],[9,30],[40,60]]}]}),
        );
        run(
            &mut draft,
            "fill",
            json!({"region":[[100,300],[300,200],[500,300]],"color":"orange"}),
        );
        run(
            &mut draft,
            "draw",
            json!({"stage":"detail","strokes":[{"points":[[5,5],[6,9]]}]}),
        );
        let last = draft.document.elements.last().unwrap().id.clone();
        run(&mut draft, "revise", json!({"delete":[last]}));
        let patch = draft.patch("Fox").unwrap();
        assert_eq!(
            store.document, base,
            "tool calls never touch the live document"
        );
        assert!(draft.scope.commit(&mut store, &patch).unwrap());
        assert_eq!(store.document.elements.len(), 6);
        assert_eq!(
            store.document.elements, draft.document.elements,
            "order survives the patch"
        );
        assert!(store.undo());
        assert_eq!(store.document, base);
        assert!(!store.undo(), "exactly one undo step");
    }

    #[test]
    fn a_stale_revision_or_changed_scope_applies_nothing() {
        let base = two_boxes();
        let mut draft = editor(base.clone(), Mode::Draw, &[]);
        run(
            &mut draft,
            "draw",
            json!({"strokes":[{"points":[[1,2],[9,30]]}]}),
        );
        let patch = draft.patch("x").unwrap();
        let mut store = Store::new(base.clone()).unwrap();
        store.revision = 8;
        assert!(draft.scope.commit(&mut store, &patch).is_err());
        store.revision = 7;
        let closed = Scope {
            add: false,
            edit: Edit::Only(HashSet::new()),
            region: None,
        };
        assert!(closed.commit(&mut store, &patch).is_err());
        assert_eq!(store.document, base);
        assert!(!store.undo());
        let error = fails(
            &mut draft,
            "draw",
            json!({"revision":6,"strokes":[{"points":[[1,2],[9,30]]}]}),
        );
        assert!(error.contains("revision 7"), "{error}");
        run(
            &mut draft,
            "draw",
            json!({"revision":"7","strokes":[{"points":[[1,2],[9,30]]}]}),
        );
    }

    #[test]
    fn every_mode_enforces_its_scope() {
        // Draw adds, and leaves what it was not given alone.
        let mut draft = editor(two_boxes(), Mode::Draw, &[]);
        assert!(fails(&mut draft, "revise", json!({"delete":["a"]})).contains("outside"));
        assert!(
            fails(
                &mut draft,
                "revise",
                json!({"move":[{"ids":["b"],"by":[10,0]}]})
            )
            .contains("outside")
        );
        // A selection may be changed, and nothing else.
        let mut draft = editor(two_boxes(), Mode::Draw, &["a"]);
        run(
            &mut draft,
            "revise",
            json!({"move":[{"ids":["a"],"by":[10,0]}]}),
        );
        assert!(
            fails(
                &mut draft,
                "revise",
                json!({"move":[{"ids":["b"],"by":[10,0]}]})
            )
            .contains("outside")
        );
        // Annotate never changes what it marks, even when selected.
        let mut draft = editor(two_boxes(), Mode::Annotate, &["a"]);
        assert!(
            fails(
                &mut draft,
                "revise",
                json!({"move":[{"ids":["a"],"by":[10,0]}]})
            )
            .contains("outside")
        );
        // Tidy with a selection edits it and adds nothing.
        let mut draft = editor(two_boxes(), Mode::Tidy, &["a"]);
        run(
            &mut draft,
            "revise",
            json!({"style":[{"ids":["a"],"color":"#112233"}]}),
        );
        assert!(
            fails(
                &mut draft,
                "shapes",
                json!({"shapes":[{"kind":"rect","at":[0,0],"box":[50,50]}]})
            )
            .contains("not allowed")
        );
        assert!(fails(&mut draft, "revise", json!({"delete":["b"]})).contains("outside"));
        // Tidy without one may do anything.
        let mut draft = editor(two_boxes(), Mode::Tidy, &[]);
        run(&mut draft, "revise", json!({"delete":["b"]}));
        assert!(
            draft.patch("x").unwrap().upsert_elements.is_empty(),
            "a detached connector belongs to the deletion"
        );
        assert_eq!(
            draft
                .scope
                .apply(&draft.base, &draft.patch("x").unwrap())
                .unwrap()
                .elements,
            draft.document.elements
        );
    }

    #[test]
    fn a_region_confines_what_a_run_may_add_or_change() {
        // two_boxes: a and b. Confine the run to a small corner around a.
        let base = two_boxes();
        let a = base.elements.iter().find(|e| e.id == "a").unwrap().clone();
        let region = [a.x - 5.0, a.y - 5.0, a.x + a.w + 5.0, a.y + a.h + 5.0];
        let mut draft = editor(base.clone(), Mode::Tidy, &["a"]);
        draft.scope = Mode::Tidy.scope_in(&["a".to_owned()], &[], Some(region));
        // Moving a inside the region is fine.
        run(
            &mut draft,
            "revise",
            json!({"move":[{"ids":["a"],"by":[3,0]}]}),
        );
        // Pushing it out of the region is refused, and so is b, which was never in scope.
        let error = fails(
            &mut draft,
            "revise",
            json!({"move":[{"ids":["a"],"by":[400,0]}]}),
        );
        assert!(error.contains("region"), "{error}");
        assert!(fails(&mut draft, "revise", json!({"delete":["b"]})).contains("outside"));
        // A Draw run in the region may add, but only inside it.
        let mut draw = editor(base, Mode::Draw, &[]);
        draw.scope = Mode::Draw.scope_in(&[], &[], Some(region));
        run(
            &mut draw,
            "draw",
            json!({"strokes":[{"points":[[a.x, a.y],[a.x + 10.0, a.y + 10.0]]}]}),
        );
        let error = fails(
            &mut draw,
            "draw",
            json!({"strokes":[{"points":[[a.x + 600.0, a.y + 500.0],[a.x + 700.0, a.y + 600.0]]}]}),
        );
        assert!(error.contains("region"), "{error}");
    }

    #[test]
    fn tidy_in_an_empty_region_may_not_fall_back_to_the_whole_canvas() {
        let scope = Mode::Tidy.scope_in(&[], &[], Some([0.0, 0.0, 10.0, 10.0]));
        assert!(!scope.may_edit("a"));
        assert!(
            Mode::Tidy.scope(&[], &[]).may_edit("a"),
            "without a region it is the whole canvas"
        );
        assert!(scope.describe().contains("only inside the region"));
    }

    #[test]
    fn follow_ups_may_change_their_own_earlier_strokes() {
        let mut draft = editor(two_boxes(), Mode::Draw, &[]);
        draft.scope = Mode::Draw.scope(&[], &["b".into()]);
        run(&mut draft, "revise", json!({"delete":["b"]}));
        assert!(fails(&mut draft, "revise", json!({"delete":["a"]})).contains("outside"));
    }

    #[test]
    fn a_run_that_unlocks_and_then_changes_a_locked_element_commits_once() {
        let base = two_boxes();
        let mut document = base.clone();
        document.elements[0].locked = true;
        let x = document.elements[0].x;
        let mut store = Store::new(document.clone()).unwrap();
        store.revision = 7;
        let mut draft = editor(document, Mode::Draw, &["a"]);
        run(&mut draft, "revise", json!({"unlock":["a"]}));
        run(
            &mut draft,
            "revise",
            json!({"move":[{"ids":["a"],"by":[10,0]}]}),
        );
        let patch = draft.patch("Unlock and move a").unwrap();
        assert!(draft.scope.commit(&mut store, &patch).unwrap());
        let a = store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        assert!(!a.locked && a.x == x + 10.0);
        assert!(store.undo());
        assert!(
            store
                .document
                .elements
                .iter()
                .find(|e| e.id == "a")
                .unwrap()
                .locked,
            "one undo step puts the lock back"
        );
    }

    #[test]
    fn locked_elements_and_unlisted_tools_are_refused() {
        let mut doc = two_boxes();
        doc.elements[0].locked = true;
        let mut draft = editor(doc, Mode::Tidy, &[]);
        assert!(
            fails(
                &mut draft,
                "revise",
                json!({"move":[{"ids":["a"],"by":[1,1]}]})
            )
            .contains("locked")
        );
    }

    #[test]
    fn the_editor_offers_every_editing_tool_in_any_working_mode() {
        // The editor agent has one tool list; the working mode only sets defaults and checks.
        let mut draft = editor(two_boxes(), Mode::Annotate, &[]);
        let result = call(&mut draft, "tidy", &json!({}), &mut Recorder::default());
        assert!(
            !result.value.to_string().contains("not available"),
            "{}",
            result.value
        );
        let mut draft = editor(two_boxes(), Mode::Annotate, &[]);
        let result = call(
            &mut draft,
            "layout_align",
            &json!({"ids":["a"],"mode":"grid"}),
            &mut Recorder::default(),
        );
        assert!(
            !result.value.to_string().contains("not available"),
            "{}",
            result.value
        );
    }

    #[test]
    fn live_runs_enforce_the_same_mode_allowlist() {
        let mut draft = Draft::new(two_boxes(), 7, Profile::Live, Mode::Annotate);
        draft.scope = Mode::Annotate.scope(&[], &[]);
        assert!(
            fails(
                &mut draft,
                "layout_align",
                json!({"ids":["a"],"mode":"grid"})
            )
            .contains("not available in annotate")
        );
    }

    #[test]
    fn failed_calls_leave_the_draft_and_the_host_untouched() {
        let mut draft = editor(two_boxes(), Mode::Draw, &[]);
        let before = draft.clone();
        let mut host = Recorder::default();
        let result = call(
            &mut draft,
            "draw",
            &json!({"strokes":[{"points":[[1,2],[3,4]]},{"points":[[1,2],[3,"x"]]}]}),
            &mut host,
        );
        assert!(result.error && host.changes.is_empty());
        assert_eq!(draft.document, before.document);
        assert_eq!(draft.steps, before.steps);
    }

    #[test]
    fn new_ids_skip_names_that_groups_already_use() {
        let grouped = |group: String| {
            let mut e = Element::new("rect", 0.0, 0.0);
            e.id = "a".into();
            e.group = Some(group);
            Document {
                elements: vec![e],
                ..Document::default()
            }
        };
        let mut headless = Draft::new(grouped("s1".into()), 0, Profile::Headless, Mode::Draw);
        assert_eq!(headless.new_id(), "s2");
        // On a shared canvas the stored group is prefixed, but an id must still avoid a group
        // stored under the same word.
        let mut shared = editor(Document::default(), Mode::Draw, &[]);
        let taken = format!("{}-1", shared.prefix);
        shared.document_mut().elements.push({
            let mut e = Element::new("rect", 0.0, 0.0);
            e.id = "a".into();
            e.group = Some(taken.clone());
            e
        });
        assert_ne!(shared.new_id(), taken);
    }

    #[test]
    fn new_ids_skip_ids_the_drawing_was_copied_with() {
        // The lineage's base had s1 and s2: a deleted element's id is not given out again, singly or in a batch.
        let mut d = Document::default();
        d.meta.lineage = Some(crate::merge::lineage::Lineage {
            drawing_id: "d_000000000000".into(),
            base: Some(crate::merge::lineage::Manifest {
                elements: [
                    ("s1".to_string(), "x".to_string()),
                    ("s2".to_string(), "y".to_string()),
                ]
                .into_iter()
                .collect(),
                ..Default::default()
            }),
            ..Default::default()
        });
        let mut headless = Draft::new(d, 0, Profile::Headless, Mode::Draw);
        assert_eq!(headless.new_id(), "s3");
        assert_eq!(
            headless.reserve_ids(2, &[]),
            vec!["s4".to_string(), "s5".to_string()]
        );
    }

    #[test]
    fn a_new_group_name_is_free_as_an_element_id_too() {
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = "grp_s1".into();
        let mut d = Draft::new(
            Document {
                elements: vec![e],
                ..Document::default()
            },
            0,
            Profile::Headless,
            Mode::Draw,
        );
        let name = d.new_group("grp_");
        assert_ne!(name, "grp_s1");
        assert!(d.element(&name).is_none());
        assert!(!d.group_taken(&name));
    }

    #[test]
    fn groups_and_ids_stay_apart_on_a_shared_canvas() {
        let mut doc = two_boxes();
        doc.elements[0].group = Some("head".into());
        let mut draft = editor(doc, Mode::Draw, &[]);
        run(
            &mut draft,
            "draw",
            json!({"group":"head","strokes":[{"points":[[1,2],[3,4]]}]}),
        );
        let added: Vec<_> = draft.added().cloned().collect();
        assert_ne!(added[0].group.as_deref(), Some("head"));
        let mut problems = Problems::default();
        assert_eq!(
            draft.resolve(&["head".into()], "ids", &mut problems),
            [added[0].id.clone()]
        );
        assert!(problems.is_empty());
        draft.resolve(&["haed".into()], "ids", &mut problems);
        assert!(problems.to_string().contains("did you mean `head`"));
        assert!(
            fails(
                &mut draft,
                "draw",
                json!({"strokes":[{"id":"a","points":[[1,2],[3,4]]}]})
            )
            .contains("already used")
        );
    }

    #[test]
    fn patches_reproduce_the_draft_for_every_kind_of_change() {
        let base = two_boxes();
        let mut draft = editor(base.clone(), Mode::Tidy, &[]);
        run(
            &mut draft,
            "draw",
            json!({"strokes":[{"id":"n1","points":[[1,2],[3,4]]},{"id":"n2","points":[[1,2],[9,4]]}]}),
        );
        run(
            &mut draft,
            "revise",
            json!({"move":[{"ids":["a"],"by":[5,5]}],"delete":["b"],"back":["n2"]}),
        );
        let patch = draft.patch("x").unwrap();
        assert_eq!(
            draft.scope.apply(&base, &patch).unwrap().elements,
            draft.document.elements
        );
        assert_eq!(patch.delete_ids, ["b"]);
        assert_eq!(
            patch
                .upsert_elements
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "n2", "n1"]
        );
    }

    /// Changes the store the way the person would, as one step.
    fn person(store: &mut Store, edit: impl FnOnce(&mut Document)) {
        let mut next = store.document.clone();
        edit(&mut next);
        store.commit(next).unwrap();
    }

    #[test]
    fn an_unrelated_edit_during_a_run_no_longer_fails_the_commit() {
        let base = two_boxes();
        let mut store = Store::new(base.clone()).unwrap();
        let mut draft = editor(base.clone(), Mode::Draw, &[]);
        run(
            &mut draft,
            "draw",
            json!({"strokes":[{"points":[[1,2],[9,30]]}]}),
        );
        let patch = draft.patch("x").unwrap();
        // The run was built against revision 7; the person moves b, which the patch does not touch.
        person(&mut store, |d| d.elements[1].x += 50.0);
        assert!(
            draft
                .scope
                .commit_rebased(&mut store, &base, &patch)
                .unwrap()
        );
        assert_eq!(store.document.elements.len(), 4);
        assert!(
            store
                .document
                .elements
                .iter()
                .any(|e| e.id == "b" && e.x == base.elements[1].x + 50.0),
            "the person's move is kept"
        );
        assert!(
            store
                .document
                .elements
                .iter()
                .any(|e| e.id == patch.upsert_elements[0].id),
            "the run's stroke lands"
        );
    }

    #[test]
    fn a_concurrent_change_to_an_element_the_patch_touches_fails_and_changes_nothing() {
        let base = two_boxes();
        let mut store = Store::new(base.clone()).unwrap();
        let mut draft = editor(base.clone(), Mode::Tidy, &["a"]);
        run(
            &mut draft,
            "revise",
            json!({"style":[{"ids":["a"],"color":"#112233"}]}),
        );
        let patch = draft.patch("restyle a").unwrap();
        person(&mut store, |d| d.elements[0].x += 10.0);
        let before = store.document.clone();
        let error = draft
            .scope
            .commit_rebased(&mut store, &base, &patch)
            .unwrap_err();
        assert!(
            error.contains("a was changed while AI was working"),
            "{error}"
        );
        assert_eq!(store.document, before);
    }

    #[test]
    fn an_element_the_person_deleted_meanwhile_fails_a_patch_that_changes_it() {
        let base = two_boxes();
        let mut store = Store::new(base.clone()).unwrap();
        let mut draft = editor(base.clone(), Mode::Tidy, &["a"]);
        run(
            &mut draft,
            "revise",
            json!({"style":[{"ids":["a"],"color":"#112233"}]}),
        );
        let patch = draft.patch("restyle a").unwrap();
        person(&mut store, |d| {
            d.elements.retain(|e| e.id != "a" && e.id != "ab")
        });
        let before = store.document.clone();
        let error = draft
            .scope
            .commit_rebased(&mut store, &base, &patch)
            .unwrap_err();
        assert!(
            error.contains("a was changed while AI was working"),
            "{error}"
        );
        assert_eq!(store.document, before);
    }

    #[test]
    fn a_new_element_the_run_adds_may_not_replace_one_the_person_added() {
        let base = two_boxes();
        let mut store = Store::new(base.clone()).unwrap();
        let mut patch_element = Element::new("rect", 0.0, 0.0);
        patch_element.id = "new-1".into();
        let patch = Patch {
            base_revision: 7,
            operation_id: "run".into(),
            summary: String::new(),
            delete_ids: Vec::new(),
            upsert_elements: vec![patch_element],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        person(&mut store, |d| {
            let mut own = Element::new("ellipse", 10.0, 10.0);
            own.id = "new-1".into();
            d.elements.push(own);
        });
        let error = Scope::everything()
            .commit_rebased(&mut store, &base, &patch)
            .unwrap_err();
        assert!(error.contains("new-1 collides"), "{error}");
    }

    #[test]
    fn a_rebased_commit_is_one_undo_step_on_top_of_the_persons_edit() {
        let base = two_boxes();
        let mut store = Store::new(base.clone()).unwrap();
        let mut draft = editor(base.clone(), Mode::Draw, &[]);
        run(
            &mut draft,
            "draw",
            json!({"strokes":[{"points":[[1,2],[9,30]]}]}),
        );
        let patch = draft.patch("x").unwrap();
        person(&mut store, |d| d.elements[1].x += 50.0);
        let person_document = store.document.clone();
        assert!(
            draft
                .scope
                .commit_rebased(&mut store, &base, &patch)
                .unwrap()
        );
        assert!(store.undo());
        assert_eq!(store.document, person_document, "only the run is undone");
        assert!(store.undo());
        assert_eq!(store.document, base);
        assert!(!store.undo(), "exactly one step for the run");
    }

    #[test]
    fn a_library_only_change_is_a_patch_and_commits_with_its_elements() {
        // A components call that changes only a token changed the drawing:
        // patch() carries it (no elements), and applying the patch to the
        // base gives the draft's document, library included.
        let base = two_boxes();
        let mut draft = editor(base.clone(), Mode::Draw, &[]);
        draft.scope = Scope::everything();
        run(
            &mut draft,
            "components",
            json!({"op":"define_token","name":"Brand","value":"#112233"}),
        );
        let patch = draft
            .patch("x")
            .expect("a library-only change is not a no-op");
        assert!(patch.upsert_elements.is_empty() && patch.delete_ids.is_empty());
        let tokens = patch.tokens.clone().expect("the token section rides along");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].name, "Brand");
        assert!(patch.components.is_none() && patch.named_styles.is_none());
        let applied = draft.scope.apply(&base, &patch).unwrap();
        assert_eq!(applied.tokens, draft.document.tokens);
        assert_eq!(applied.elements, draft.document.elements);
    }

    #[test]
    fn a_confined_scope_refuses_a_library_patch_whatever_built_it() {
        // The scope check is the gate every path shares (tool calls, the
        // legacy patch tool, the final commit): hand-built library patches
        // are refused by a selection scope and by a region scope alike, and
        // accepted by a whole-drawing one.
        let base = two_boxes();
        let patch = Patch {
            base_revision: 7,
            operation_id: "run".into(),
            summary: String::new(),
            delete_ids: Vec::new(),
            upsert_elements: Vec::new(),
            components: None,
            tokens: Some(vec![crate::components::DesignToken {
                name: "Brand".into(),
                kind: crate::components::TokenKind::Color,
                value: "#112233".into(),
            }]),
            named_styles: None,
            lineage: None,
        };
        let selected = editor(base.clone(), Mode::Tidy, &["a"]);
        let error = selected.scope.check(&base, &patch).unwrap_err();
        assert!(error.contains("whole"), "{error}");
        let confined = Scope::everything().within(Some([0.0, 0.0, 100.0, 100.0]));
        assert!(confined.check(&base, &patch).unwrap_err().contains("whole"));
        assert!(Scope::everything().check(&base, &patch).is_ok());
        // An element-only patch from the same confined scope still checks:
        // scope confinement did not become a library ban on instances.
        let mut element_only = patch.clone();
        element_only.tokens = None;
        assert!(selected.scope.check(&base, &element_only).is_ok());
    }

    /// Workload timings mirroring bench/crtalo_bench/perf.py: N labelled rects plus
    /// N-1 bound arrows (2N-1 elements), built through the shapes tool in batches of
    /// 200, then read back with get_state. Sizes are shape counts, not element counts.
    /// Ignored: run the perf_workloads test with --ignored --nocapture (docs/features/perf.md).
    #[test]
    #[ignore = "performance harness; see docs/features/perf.md"]
    fn perf_workloads() {
        use std::time::Instant;
        for n in [100usize, 500, 1000, 5000] {
            let cols = ((n as f32 * 1.5).sqrt().ceil() as usize).clamp(1, 50);
            let rows = n.div_ceil(cols);
            let width = (cols * 150 + 80) as f32;
            let height = (rows * 110 + 80) as f32;
            let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
            d.canvas = [0.0, 0.0, width, height];
            let shapes: Vec<serde_json::Value> = (0..n)
                .map(|i| {
                    let (r, c) = (i / cols, i % cols);
                    json!({"id": format!("n{i}"), "kind": "rect",
                           "at": [40 + c * 150, 40 + r * 110], "box": [110, 70],
                           "label": format!("N{i}")})
                })
                .collect();
            let arrows: Vec<serde_json::Value> = (0..n.saturating_sub(1))
                .map(|i| json!({"id": format!("e{i}"), "from": format!("n{i}"), "to": format!("n{}", i + 1)}))
                .collect();
            let start = Instant::now();
            for batch in shapes.chunks(200) {
                run(&mut d, "shapes", json!({"shapes": batch}));
            }
            let shapes_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            for batch in arrows.chunks(200) {
                run(&mut d, "shapes", json!({"arrows": batch}));
            }
            let arrows_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            run(&mut d, "get_state", json!({}));
            let state_ms = start.elapsed().as_secs_f64() * 1000.0;
            // Ten arrow-only queries: the first remembers every arrow's bounds, the
            // rest are served from them (see `bounds_with`).
            let start = Instant::now();
            for _ in 0..10 {
                run(&mut d, "get_state", json!({"query": {"kinds": ["arrow"]}}));
            }
            let query_ms = start.elapsed().as_secs_f64() * 1000.0 / 10.0;
            let start = Instant::now();
            let cloned = d.clone();
            let clone_ms = start.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "PERF shapes={n} elements={} shapes_ms={shapes_ms:.1} arrows_ms={arrows_ms:.1} build_ms={:.1} get_state_ms={state_ms:.1} query_arrows_ms={query_ms:.1} draft_clone_ms={clone_ms:.1}",
                d.document.elements.len(),
                shapes_ms + arrows_ms,
            );
            assert_eq!(cloned.document.elements.len(), d.document.elements.len());
        }
    }

    #[test]
    fn a_checkpoint_rolls_back_an_accepted_change_without_cloning_the_draft() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "a", "kind": "rect", "at": [0, 0], "box": [10, 10]}]}),
        );
        let checkpoint = d.checkpoint();
        let mut next = d.stage();
        next.elements[0].x = 500.0;
        d.accept(next, None, &mut Recorder::default()).unwrap();
        assert_eq!(d.element("a").unwrap().x, 500.0);
        assert_eq!(d.steps, 2);
        d.rollback(checkpoint);
        assert_eq!(d.element("a").unwrap().x, 0.0);
        assert_eq!(d.steps, 1);
        // And a committed checkpoint keeps the change.
        let checkpoint = d.checkpoint();
        let mut next = d.stage();
        next.elements[0].x = 700.0;
        d.accept(next, None, &mut Recorder::default()).unwrap();
        d.commit_checkpoint(checkpoint);
        assert_eq!(d.element("a").unwrap().x, 700.0);
    }

    #[test]
    fn a_failed_call_rolls_back_the_document_and_the_id_counter() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "a", "kind": "rect", "at": [0, 0], "box": [10, 10]}]}),
        );
        let before = d.document.clone();
        fails(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"kind": "rect", "at": [50, 0], "box": [10, 10]},
                {"kind": "banana", "at": [90, 0], "box": [10, 10]}
            ]}),
        );
        assert_eq!(d.document, before);
        assert_eq!(d.next, 0, "the failed call spent no ids");
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"kind": "rect", "at": [50, 0], "box": [10, 10]}]}),
        );
        assert!(d.element("s1").is_some(), "the retry gets the first id");
    }

    #[test]
    fn incremental_validation_still_refuses_an_invalid_change() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "a", "kind": "rect", "at": [0, 0], "box": [10, 10]}]}),
        );
        let mut next = d.stage();
        next.elements[0].style.stroke = "not-a-colour".into();
        let error = d
            .accept(next, None, &mut Recorder::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("Invalid geometry"), "{error}");
        assert_ne!(d.element("a").unwrap().style.stroke, "not-a-colour");
    }

    #[test]
    fn incremental_validation_falls_back_when_an_unchanged_arrow_loses_its_shape() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "a", "kind": "rect", "at": [0, 0], "box": [10, 10]},
                    {"id": "b", "kind": "rect", "at": [100, 0], "box": [10, 10]}
                ],
                "arrows": [{"id": "ab", "from": "a", "to": "b"}]
            }),
        );
        // Delete b without detaching its arrow: only the full validation sees the
        // dangling binding, so the incremental check must fall back to it.
        let mut next = d.stage();
        next.elements.retain(|e| e.id != "b");
        let error = d
            .accept(next, None, &mut Recorder::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("Invalid connector binding"), "{error}");
        assert!(d.element("b").is_some());
    }

    #[test]
    fn a_document_changed_behind_the_drafts_back_is_validated_in_full() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "a", "kind": "rect", "at": [0, 0], "box": [10, 10]}]}),
        );
        let mut bad = Element::new("rect", 0.0, 0.0);
        bad.id = "bad".into();
        bad.style.stroke = "nope".into();
        d.document_mut().elements.push(bad);
        // A valid change elsewhere must not smuggle the pushed element past validation:
        // its length changed the document's shape, so accept validates in full.
        let mut next = d.stage();
        next.elements[0].x = 9.0;
        let error = d
            .accept(next, None, &mut Recorder::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("Invalid geometry"), "{error}");
    }

    #[test]
    fn a_draft_shares_its_base_until_the_first_accept() {
        let mut d = Draft::new(two_boxes(), 0, Profile::Headless, Mode::Draw);
        assert!(Arc::ptr_eq(&d.base, &d.document), "new copies no document");
        let shared = d.document.clone();
        let clone = d.clone();
        assert!(
            Arc::ptr_eq(&clone.document, &shared),
            "a draft clone shares the snapshot"
        );
        assert!(Arc::ptr_eq(&clone.base, &shared));
        // A staged change replaces the document; the frozen base is untouched, which is
        // what the scope checks read.
        let mut next = d.stage();
        next.elements[0].x += 10.0;
        d.accept(next, None, &mut Recorder::default()).unwrap();
        assert!(Arc::ptr_eq(&d.base, &shared));
        assert!(!Arc::ptr_eq(&d.document, &shared));
        let x = d.base.elements[0].x;
        assert_eq!(d.element("a").unwrap().x, x + 10.0);
        assert_eq!(d.base.elements[0].x, x, "the base snapshot did not move");
        assert!(d.changed());
        // A clone taken now still sees the old document, and restoring it (the script
        // engine's rollback) brings its bounds cache back with it.
        let before = d.clone();
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["a"],"by":[50,0]}]}),
        );
        assert_eq!(before.element("a").unwrap().x, x + 10.0);
        d = before;
        assert_eq!(d.element("a").unwrap().x, x + 10.0);
        // Rebase (the script engine, between inner calls) shares again, copying nothing.
        d.rebase();
        assert!(Arc::ptr_eq(&d.base, &d.document));
        assert!(!d.changed());
    }

    /// The remembered bounds of every arrow, against a fresh reading that bypasses the cache.
    fn bounds_match_fresh(d: &Draft) {
        let index = crate::geometry::Index::new(&d.document);
        for e in d.document.elements.iter().filter(|e| e.kind == "arrow") {
            assert_eq!(
                d.bounds_with(&index, e),
                geometry::element_bounds_with(&index, e),
                "stale remembered bounds for {}",
                e.id
            );
        }
    }

    #[test]
    fn remembered_arrow_bounds_survive_moves_deletes_and_restores() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        d.canvas = [0.0, 0.0, 1200.0, 800.0];
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "a", "kind": "rect", "at": [100, 100], "box": [80, 40]},
                {"id": "b", "kind": "rect", "at": [400, 100], "box": [80, 40]}
            ], "arrows": [{"id": "ab", "from": "a", "to": "b"}]}),
        );
        bounds_match_fresh(&d);
        assert!(
            d.bounds_cache.borrow().entries.contains_key("ab"),
            "the arrow's bounds are remembered"
        );
        // Moving an endpoint moves the arrow with it.
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["a"],"by":[60,25]}]}),
        );
        bounds_match_fresh(&d);
        // A multi-edit: move a and delete its partner in one call. The arrow detaches.
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["a"],"by":[10,0]}],"delete":["b"]}),
        );
        bounds_match_fresh(&d);
        assert!(d.element("ab").is_some());
        // A rolled-back call restores the document and drops what it remembered.
        // (A direct accept, as a tool call's checkpoint sees it: `call` commits its own
        // checkpoint on success, so the outer one is exercised the way `call` uses it.)
        let shared = d.document.clone();
        let checkpoint = d.checkpoint();
        let mut next = d.stage();
        next.elements.iter_mut().find(|e| e.id == "a").unwrap().x += 5.0;
        d.accept(next, None, &mut Recorder::default()).unwrap();
        bounds_match_fresh(&d);
        d.rollback(checkpoint);
        assert!(
            Arc::ptr_eq(&d.document, &shared),
            "the snapshot itself is restored"
        );
        assert!(
            d.bounds_cache.borrow().entries.is_empty(),
            "bounds computed for the undone document are not served"
        );
        bounds_match_fresh(&d);
        // The deleted id is free again, and an arrow bound to the new shape reads fresh.
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "b", "kind": "rect", "at": [700, 100], "box": [80, 40]}],
                   "arrows": [{"id": "ab2", "from": "a", "to": "b"}]}),
        );
        bounds_match_fresh(&d);
    }

    #[test]
    fn an_unrelated_move_keeps_other_arrows_remembered_bounds() {
        let mut doc = two_boxes();
        let mut c = Element::new("rect", 700.0, 100.0);
        c.id = "c".into();
        doc.elements.push(c);
        let mut ac = Element::new("arrow", 0.0, 0.0);
        ac.id = "ac".into();
        ac.points = vec![[0.0, 0.0], [200.0, 0.0]];
        ac.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("c".into()),
            ..Bindings::default()
        });
        doc.elements.push(ac);
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        bounds_match_fresh(&d);
        assert_eq!(d.bounds_cache.borrow().entries.len(), 2);
        // Moving b reaches ab but not ac: ac's entry is the expense saved.
        let mut next = d.stage();
        next.elements[1].x += 40.0;
        d.accept(next, None, &mut Recorder::default()).unwrap();
        let cache = d.bounds_cache.borrow();
        assert!(!cache.entries.contains_key("ab"));
        assert!(
            cache.entries.contains_key("ac"),
            "an untouched arrow stays remembered"
        );
        drop(cache);
        bounds_match_fresh(&d);
        // Moving their shared endpoint a reaches both.
        let mut next = d.stage();
        next.elements[0].x += 40.0;
        d.accept(next, None, &mut Recorder::default()).unwrap();
        assert_eq!(d.bounds_cache.borrow().entries.len(), 0);
        bounds_match_fresh(&d);
    }

    #[test]
    fn a_parent_move_and_a_linked_table_edit_drop_the_arrows_reaching_them() {
        // An arrow housed in a frame: moving the frame alone (the child is stored
        // unchanged) still drops the child's remembered bounds.
        let mut doc = two_boxes();
        let mut frame = Element::new("frame", 0.0, 300.0);
        frame.id = "f".into();
        (frame.w, frame.h) = (500.0, 300.0);
        doc.elements.push(frame);
        doc.elements[2].parent = Some("f".into());
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        bounds_match_fresh(&d);
        assert!(d.bounds_cache.borrow().entries.contains_key("ab"));
        let mut next = d.stage();
        next.elements.iter_mut().find(|e| e.id == "f").unwrap().x += 25.0;
        d.accept(next, None, &mut Recorder::default()).unwrap();
        assert!(
            !d.bounds_cache.borrow().entries.contains_key("ab"),
            "a changed parent reaches its housed arrow"
        );
        bounds_match_fresh(&d);

        // An arrow bound to a chart whose table changed: the chart changes through its
        // table, and the arrow through the chart.
        let mut d = super::super::testing::linked_chart();
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "r1", "kind": "rect", "at": [0, 400], "box": [80, 40]}],
                   "arrows": [{"id": "ac", "from": "r1", "to": "c1"}]}),
        );
        bounds_match_fresh(&d);
        assert!(d.bounds_cache.borrow().entries.contains_key("ac"));
        let mut next = d.stage();
        let table = next.elements.iter_mut().find(|e| e.id == "t1").unwrap();
        table.table.as_mut().unwrap().rows[1][1] = "99".into();
        d.accept(next, None, &mut Recorder::default()).unwrap();
        assert!(
            !d.bounds_cache.borrow().entries.contains_key("ac"),
            "a table edit reaches the chart and its arrow"
        );
        bounds_match_fresh(&d);
    }

    #[test]
    fn a_change_behind_the_drafts_back_drops_remembered_bounds() {
        let mut d = Draft::new(two_boxes(), 0, Profile::Headless, Mode::Draw);
        bounds_match_fresh(&d);
        assert!(d.bounds_cache.borrow().entries.contains_key("ab"));
        // Moving an endpoint in place (still shared with the base, so the snapshot is
        // copied) and pushing a new element both change the document's shape.
        d.document_mut().elements[0].x += 300.0;
        bounds_match_fresh(&d);
        let mut c = Element::new("rect", 900.0, 100.0);
        c.id = "c".into();
        d.document_mut().elements.push(c);
        bounds_match_fresh(&d);
    }

    #[test]
    fn reserved_ids_skip_taken_ids_groups_and_the_batch() {
        let mut taken_box = Element::new("rect", 0.0, 0.0);
        taken_box.id = "s1".into();
        let mut grouped = Element::new("rect", 20.0, 0.0);
        grouped.id = "other".into();
        grouped.group = Some("s2".into());
        let document = Document {
            elements: vec![taken_box, grouped],
            ..Default::default()
        };
        let mut d = Draft::new(document, 0, Profile::Headless, Mode::Diagram);
        let ids = d.reserve_ids(2, &["s3".into()]);
        assert_eq!(ids, ["s4", "s5"]);
    }

    #[test]
    fn incremental_validation_rejects_verbatim_duplicate_elements() {
        let mut a = Element::new("rect", 10.0, 10.0);
        a.id = "a".into();
        let before = Document {
            elements: vec![a.clone()],
            ..Document::default()
        };
        let mut draft = Draft::new(before, 0, Profile::Headless, Mode::Diagram);
        let next = Document {
            elements: vec![a.clone(), a],
            ..Document::default()
        };
        let err = draft
            .accept(next, None, &mut Recorder::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("duplicate"), "{err}");
    }
}
