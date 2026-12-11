//! A drawing in progress: strokes accumulate here and leave as one patch.
use super::args::Problems;
use super::geometry::{self, Rect};
use super::{Host, Mode, Picture, Profile, look::Snapshot};
use crate::scene::{Document, Element, Patch, Stage, Store, VERSION, apply_patch, detach_deleted};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
        let existing: HashMap<&str, &Element> =
            base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
        let edits = patch
            .delete_ids
            .iter()
            .map(String::as_str)
            .chain(patch.upsert_elements.iter().map(|e| e.id.as_str()));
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
                        && !current.is_some_and(|c| {
                            c.elements.iter().any(|n| n.id == e.id && !n.locked)
                        })
                        && !patch
                            .upsert_elements
                            .iter()
                            .find(|u| u.id == e.id)
                            .is_some_and(|next| unlocks_only(e, next))
                        && (patch.delete_ids.iter().any(|d| d == id)
                            || !untraces(e, &patch.upsert_elements, id)) =>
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
        for e in &patch.upsert_elements {
            if !self.allows_bounds(geometry::element_bounds(document, e)) {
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
    /// in `base`: see Store::patch_rebased. Returns whether anything changed.
    pub fn commit_rebased(
        &self,
        store: &mut Store,
        base: &Document,
        patch: &Patch,
    ) -> Result<bool, String> {
        self.check_commit(base, patch)?;
        self.check_region(&store.document, patch)?;
        store.patch_rebased(patch, base)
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
    if let Some(id) = deletes
        .iter()
        .find(|id| document.elements.iter().any(|e| e.id == **id && e.locked))
    {
        return Some(id.clone());
    }
    upserts
        .iter()
        .find(|next| {
            document
                .elements
                .iter()
                .find(|current| current.id == next.id)
                .is_some_and(|current| {
                    current.locked
                        && current != *next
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
    /// The frozen scene this run started from.
    pub base: Document,
    pub document: Document,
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
    next: u32,
}

impl Draft {
    pub fn new(document: Document, revision: u64, profile: Profile, mode: Mode) -> Self {
        let prefix = match profile {
            Profile::Headless => "s".to_owned(),
            _ => format!("a{}", &uuid::Uuid::new_v4().simple().to_string()[..5]),
        };
        Self {
            base: document.clone(),
            document,
            revision,
            profile,
            mode,
            scope: if profile == Profile::Headless {
                Scope::everything()
            } else {
                Scope::default()
            },
            canvas: [0.0, 0.0, 1200.0, 800.0],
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
            next: 0,
        }
    }

    pub fn changed(&self) -> bool {
        self.document != self.base
    }

    /// Everything drawn so far as one patch, or None when nothing changed.
    pub fn patch(&self, summary: &str) -> Option<Patch> {
        let (delete_ids, upsert_elements) = diff(&self.base, &self.document);
        if delete_ids.is_empty() && upsert_elements.is_empty() {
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
            if !self.taken(&id) && !self.group_taken(&id) {
                return id;
            }
        }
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
        let mut out: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (i, name) in names.iter().enumerate() {
            let group = self.group(name);
            let preferred_exists = self
                .document
                .elements
                .iter()
                .any(|e| e.group.as_deref() == Some(group.as_str()));
            let found: Vec<String> = if self.element(name).is_some() {
                vec![name.clone()]
            } else {
                self.document
                    .elements
                    .iter()
                    .filter(|e| {
                        e.group.as_deref() == Some(group.as_str())
                            || (!preferred_exists
                                && group != *name
                                && e.group.as_deref() == Some(name.as_str()))
                    })
                    .map(|e| e.id.clone())
                    .collect()
            };
            if found.is_empty() {
                let known = self.document.elements.iter().flat_map(|e| {
                    std::iter::once(e.id.as_str())
                        .chain(e.group.as_deref().map(|g| self.group_name(g)))
                });
                let hint = super::args::closest(name, known)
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

    /// Adds elements on top, or behind a given element where the order may change.
    pub fn insert(
        &self,
        next: &mut Document,
        elements: Vec<Element>,
        before: Option<&str>,
    ) -> bool {
        let first_new = next
            .elements
            .iter()
            .position(|e| !self.is_fixed(&e.id))
            .unwrap_or(next.elements.len());
        let wanted = before.and_then(|id| next.elements.iter().position(|e| e.id == id));
        let index = wanted.unwrap_or(next.elements.len()).max(first_new);
        let exact = wanted.is_none_or(|w| w >= first_new);
        next.elements.splice(index..index, elements);
        exact
    }

    /// Adds elements at an index of the document. An index among elements already on the canvas
    /// is raised to the first new element, as `insert` does. Returns whether the index was kept.
    pub fn insert_at(&self, next: &mut Document, elements: Vec<Element>, index: usize) -> bool {
        let first_new = next
            .elements
            .iter()
            .position(|e| !self.is_fixed(&e.id))
            .unwrap_or(next.elements.len());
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
        if next == self.document {
            return Ok(Change::default());
        }
        next.version = VERSION;
        if let Err(e) = next.validate() {
            return refuse(e);
        }
        // An element id and a group name are looked up by the same word, so one name cannot be both.
        // Only a clash this change makes is refused; one a drawing already had is left alone.
        // Every new clash is named at once, so one fix clears them all.
        let before = name_clashes(&self.document);
        let clashes: Vec<String> = name_clashes(&next)
            .difference(&before)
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
        let (delete_ids, upsert_elements) = diff(&self.base, &next);
        // A lock set during this draft protects the element as much as one the person set
        // before it. Unlocking is the one change it accepts.
        if let Some(id) = patch_locked(&self.document, &delete_ids, &upsert_elements) {
            return refuse(format!("{id} is locked"));
        }
        let patch = Patch {
            base_revision: self.revision,
            operation_id: self.prefix.clone(),
            summary: String::new(),
            delete_ids,
            upsert_elements,
        };
        if let Err(e) = self.scope.check_current(&self.base, &self.document, &patch) {
            return refuse(e);
        }
        let (removed, elements) = diff(&self.document, &next);
        let change = Change {
            elements,
            removed,
            stage,
        };
        self.document = next;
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
        let b = geometry::union_all(
            self.added()
                .filter(|e| !e.hidden)
                .map(|e| geometry::element_bounds(&self.document, e)),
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

/// Deleted IDs, and new or changed elements in order. Applying it to the first document gives the second.
pub fn diff(base: &Document, next: &Document) -> (Vec<String>, Vec<Element>) {
    let kept: HashSet<&str> = next.elements.iter().map(|e| e.id.as_str()).collect();
    let old: HashMap<&str, &Element> = base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let deleted: Vec<String> = base
        .elements
        .iter()
        .filter(|e| !kept.contains(e.id.as_str()))
        .map(|e| e.id.clone())
        .collect();
    let gone: HashSet<&str> = deleted.iter().map(String::as_str).collect();
    let changed = next
        .elements
        .iter()
        .filter(|e| match old.get(e.id.as_str()) {
            None => true,
            Some(before) if *before == *e => false,
            Some(before) => {
                // Deleting a shape detaches its connectors; that is part of the deletion, not an edit.
                let mut detached = (*before).clone();
                // A chart that cannot keep its rows counts as changed; the patch that deletes it is refused anyway.
                match detach_deleted(base, &mut detached, &gone) {
                    Ok(()) => detached != **e,
                    Err(_) => true,
                }
            }
        })
        .cloned()
        .collect();
    (deleted, changed)
}

/// Names that are both an element id and a group name in a document. Ids and group names are
/// both looked up by a word, so a word that is both would point at two things.
fn name_clashes(document: &Document) -> BTreeSet<String> {
    let groups: HashSet<&str> = document
        .elements
        .iter()
        .filter_map(|e| e.group.as_deref())
        .collect();
    document
        .elements
        .iter()
        .map(|e| e.id.as_str())
        .filter(|id| groups.contains(id))
        .map(str::to_owned)
        .collect()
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
        shared.document.elements.push({
            let mut e = Element::new("rect", 0.0, 0.0);
            e.id = "a".into();
            e.group = Some(taken.clone());
            e
        });
        assert_ne!(shared.new_id(), taken);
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
}
