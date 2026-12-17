//! The merge engine. It says what kind of merge two drawings make, applies the rules of design
//! sections 5 and 6, and keeps every conflict as a hunk the person chooses between. Nothing is saved
//! here: a merge result is a document plus its hunks, and finish() gives the document to the caller.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;
use serde_json::{Map, Value};

use super::compose;
use super::hash;
use super::keys;
use super::lineage::{self, Lineage, Manifest};
use super::order;
use super::references::{self, Field, IdMap};
use super::rules::{self, Rule};
use crate::canvas_api::geometry::{element_bounds, overlap_area, union_all};
use crate::chart_source;
use crate::components::{ComponentMaster, DesignToken, NamedStyle};
use crate::scene::{Document, Element, Meta};

/// The share of theirs' elements that must match ours by content for a drawing without lineage to count as a
/// version of ours.
pub const MATCH_RATIO: f32 = 0.3;

/// What kind of merge two drawings make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// The same drawing with a base: changes from both sides are combined.
    ThreeWay,
    /// The same drawing without a base: an id on one side is an addition; the same id differently is a conflict.
    TwoWay,
    /// No shared lineage, but enough elements match by content to treat those as the same elements.
    Matched,
    /// Unrelated: theirs is placed beside ours as one group.
    Unrelated,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::ThreeWay => "three-way",
            Kind::TwoWay => "two-way",
            Kind::Matched => "matched",
            Kind::Unrelated => "unrelated",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Place theirs beside ours whatever the lineage says.
    pub separate: bool,
}

/// Which side a choice or a value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Ours,
    Theirs,
}

/// What a hunk becomes.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Ours,
    Theirs,
    /// Ours, and theirs next to it (theirs gets a fresh id where both have the element).
    Both,
    /// Exactly these elements, for the ids the hunk decides.
    Elements(Vec<Element>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    Added,
    Changed,
    Deleted,
}

/// One change theirs makes that applies without a choice.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    /// An element id, or "meta.<key>", or "component:<id>", "token:<name>" or "style:<id>".
    pub id: String,
    pub what: What,
    /// The fields that changed, for an element changed field by field.
    pub fields: Vec<String>,
}

/// The three versions of one element (each None when absent on that side).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sides {
    pub base: Option<Element>,
    pub ours: Option<Element>,
    pub theirs: Option<Element>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HunkKind {
    /// Both sides changed the same thing differently: a choice is needed before Apply.
    Conflict,
    /// Two additions overlap in space. Both are kept by default; nothing blocks Apply.
    Overlap,
}

/// A meta key or library entry both sides changed differently. The document holds ours.
#[derive(Clone, Debug, PartialEq)]
pub struct Extra {
    pub key: String,
    pub ours: Option<Value>,
    pub theirs: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hunk {
    /// "1", "2", ... in review order.
    pub id: String,
    pub kind: HunkKind,
    pub reason: String,
    /// The elements the choice decides.
    pub ids: Vec<String>,
    /// The fields that differ, where a field-level conflict says which.
    pub fields: Vec<String>,
    /// Every element the hunk shows (the decided ones and the related ones); the box is their bounds.
    pub members: BTreeMap<String, Sides>,
    pub extra: Vec<Extra>,
    /// [x, y, w, h] of the box, with the margin of section 7.
    pub area: [f32; 4],
    /// None: unresolved (a conflict shows ours; an overlap keeps both).
    pub choice: Option<Choice>,
}

impl Hunk {
    /// True when the hunk is a meta or library conflict with no canvas elements.
    pub fn is_non_spatial(&self) -> bool {
        self.ids.is_empty() && !self.extra.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Disposition {
    /// Blank canvas: adopt theirs directly without wrapping in a "Merged drawing" frame.
    AdoptBlank,
    /// Unrelated drawing: place theirs beside ours as one group/frame, no diff review.
    PlaceSeparate,
    /// Same drawing with zero conflicts and zero overlaps: apply cleanly without diff review.
    CleanAutoApply,
    /// Same drawing with conflicts or overlaps (or compare-only): requires review.
    ReviewRequired,
}

impl Disposition {
    pub fn name(self) -> &'static str {
        match self {
            Disposition::AdoptBlank => "adopt-blank",
            Disposition::PlaceSeparate => "place-separate",
            Disposition::CleanAutoApply => "clean-auto-apply",
            Disposition::ReviewRequired => "review-required",
        }
    }
}

pub fn is_blank(doc: &Document) -> bool {
    doc.elements.is_empty() && doc.components.is_empty() && doc.named_styles.is_empty()
}

pub fn disposition(ours: &Document, result: &MergeResult, compare: bool) -> Disposition {
    if compare {
        return Disposition::ReviewRequired;
    }
    if is_blank(ours) {
        return Disposition::AdoptBlank;
    }
    if result.kind == Kind::Unrelated {
        return Disposition::PlaceSeparate;
    }
    if result.hunks.is_empty() {
        return Disposition::CleanAutoApply;
    }
    Disposition::ReviewRequired
}

#[derive(Clone, Debug)]
pub struct MergeResult {
    /// The document as it stands with every hunk's current choice applied.
    pub doc: Document,
    pub kind: Kind,
    /// The changes theirs makes that applied without a choice.
    pub applied: Vec<Change>,
    pub hunks: Vec<Hunk>,
    /// Images theirs uses that ours lacks.
    pub assets_needed: Vec<String>,
    /// Those of them that theirs carried in the file, now copied in.
    pub assets_copied: Vec<String>,
    /// The drawing id of theirs ("" when it had none).
    pub from: String,
    /// The title of theirs ("" when it had none), recorded with the merge.
    pub label: String,
    /// The document with every conflict at ours and every overlap kept.
    auto: Document,
    /// Theirs' element order, to place an element a choice brings back.
    hint: Vec<String>,
    taken: HashSet<String>,
    sides: HashMap<String, Sides>,
}

impl MergeResult {
    /// Conflict hunks nobody has chosen between yet.
    pub fn open_conflicts(&self) -> usize {
        self.hunks
            .iter()
            .filter(|h| h.kind == HunkKind::Conflict && h.choice.is_none())
            .count()
    }

    /// Base, ours, and theirs versions of an element by id.
    pub fn sides(&self, id: &str) -> Option<&Sides> {
        self.sides.get(id)
    }
}

/// A base state: the snapshot when one is at hand, else only the manifest's hashes.
struct Base {
    doc: Option<Document>,
    hashes: HashMap<String, String>,
    order: Vec<String>,
    meta: String,
    library: BTreeMap<String, String>,
}

impl Base {
    fn from_doc(doc: &Document) -> Self {
        let m = lineage::manifest(doc);
        Self {
            doc: Some(doc.clone()),
            hashes: m.elements.into_iter().collect(),
            order: m.order,
            meta: m.meta,
            library: m.library,
        }
    }

    fn from_manifest(m: &Manifest) -> Self {
        Self {
            doc: None,
            hashes: m
                .elements
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            order: m.order.clone(),
            meta: m.meta.clone(),
            library: m.library.clone(),
        }
    }

    fn elements(&self) -> HashMap<&str, &Element> {
        self.doc
            .as_ref()
            .map(|d| d.elements.iter().map(|e| (e.id.as_str(), e)).collect())
            .unwrap_or_default()
    }
}

/// The base a copy embeds (or its manifest when the snapshot is not there), from the lineage the two
/// drawings share. A snapshot that cannot be verified is used only from a fork link, where the manifest
/// alone is enough.
fn base_of(l: &Lineage, need_snapshot: bool) -> Option<Base> {
    if let Some(doc) = lineage::base_snapshot(l) {
        return Some(Base::from_doc(&doc));
    }
    if need_snapshot {
        return None;
    }
    l.base.as_ref().map(Base::from_manifest)
}

fn lineage_base(ours: &Document, theirs: &Document) -> Option<Base> {
    let tl_opt = theirs.meta.lineage.as_ref();
    let ol_opt = ours.meta.lineage.as_ref();
    let fork_from = |l: &Lineage| l.fork.as_ref().map(|f| f.from.clone());
    let mut candidates: Vec<(&Lineage, bool)> = Vec::new();
    if let (Some(ol), Some(tl)) = (ol_opt, tl_opt) {
        // Theirs is a copy of ours: its base is ours at the fork.
        if !ol.drawing_id.is_empty() && fork_from(tl).as_deref() == Some(ol.drawing_id.as_str()) {
            candidates.push((tl, false));
        }
        // Ours is a copy of theirs: its base is theirs at the fork.
        if !tl.drawing_id.is_empty() && fork_from(ol).as_deref() == Some(tl.drawing_id.as_str()) {
            candidates.push((ol, false));
        }
        // Two copies made from the same state.
        if let (Some(fo), Some(ft)) = (ol.fork.as_ref(), tl.fork.as_ref())
            && fo.from == ft.from
            && fo.at == ft.at
        {
            candidates.push((ol, false));
        }
        // The same drawing with no fork link: only a verified snapshot is a base.
        if !ol.drawing_id.is_empty() && ol.drawing_id == tl.drawing_id {
            candidates.push((ol, true));
            candidates.push((tl, true));
        }
    }
    // Fallback: theirs was forked before ours persisted its drawing_id (or ours lost lineage),
    // and theirs' base manifest still matches ours (or vice versa).
    if candidates.is_empty() {
        if let Some(tl) = tl_opt
            && tl.fork.is_some()
            && !ours.elements.is_empty()
            && tl.base.as_ref().is_some_and(|b| *b == lineage::manifest(ours))
        {
            candidates.push((tl, false));
        }
        if let Some(ol) = ol_opt
            && ol.fork.is_some()
            && !theirs.elements.is_empty()
            && ol.base.as_ref().is_some_and(|b| *b == lineage::manifest(theirs))
        {
            candidates.push((ol, false));
        }
    }
    candidates
        .into_iter()
        .find_map(|(l, need)| base_of(l, need))
}

/// The common base document between `ours` and `theirs` when lineage provides a verified snapshot.
pub fn find_base_doc(ours: &Document, theirs: &Document) -> Option<Document> {
    lineage_base(ours, theirs).and_then(|b| b.doc)
}

fn shared(ours: &Document, theirs: &Document) -> bool {
    match (ours.meta.lineage.as_ref(), theirs.meta.lineage.as_ref()) {
        (Some(o), Some(t)) => !o.drawing_id.is_empty() && o.drawing_id == t.drawing_id,
        _ => false,
    }
}

fn classify(
    ours: &Document,
    theirs: &Document,
    explicit: Option<&Document>,
    opts: Options,
) -> (Kind, Option<Base>) {
    if opts.separate {
        return (Kind::Unrelated, None);
    }
    // A base given by the caller is trusted: the caller says what it is.
    if let Some(base) = explicit {
        return (Kind::ThreeWay, Some(Base::from_doc(base)));
    }
    if let Some(base) = lineage_base(ours, theirs) {
        return (Kind::ThreeWay, Some(base));
    }
    if shared(ours, theirs) {
        return (Kind::TwoWay, None);
    }
    let theirs_count = theirs.elements.len();
    if theirs_count > 0
        && compose::matches(ours, theirs).len() as f32 / theirs_count as f32 >= MATCH_RATIO
    {
        return (Kind::Matched, None);
    }
    (Kind::Unrelated, None)
}

/// What kind of merge theirs into ours would be, decided before anything changes.
pub fn analyze(ours: &Document, theirs: &Document, base: Option<&Document>) -> Kind {
    classify(ours, theirs, base, Options::default()).0
}

/// Merges theirs into ours. The result is a proposal: nothing is saved until finish().
pub fn merge(ours: &Document, theirs: &Document, base: Option<&Document>) -> MergeResult {
    merge_with(ours, theirs, base, Options::default())
}

pub fn merge_with(
    ours: &Document,
    theirs: &Document,
    base: Option<&Document>,
    opts: Options,
) -> MergeResult {
    let (kind, base) = classify(ours, theirs, base, opts);
    let mut taken: HashSet<String> = HashSet::new();
    for doc in [ours, theirs] {
        for e in &doc.elements {
            taken.insert(e.id.clone());
            if let Some(g) = &e.group {
                taken.insert(g.clone());
            }
        }
        taken.extend(doc.components.iter().map(|m| m.id.clone()));
        taken.extend(doc.named_styles.iter().map(|s| s.id.clone()));
    }
    if let Some(b) = &base {
        taken.extend(b.hashes.keys().cloned());
        if let Some(d) = &b.doc {
            taken.extend(d.elements.iter().filter_map(|e| e.group.clone()));
        }
    }
    let from = from_id(theirs);
    let label = theirs.meta.title.clone();
    let mut result = match kind {
        Kind::Unrelated => {
            let placed = if is_blank(ours) && !opts.separate {
                compose::adopt_blank(ours, theirs)
            } else {
                compose::place(ours, theirs, &mut taken)
            };
            MergeResult {
                auto: placed.doc.clone(),
                doc: placed.doc,
                kind,
                applied: placed.changes,
                hunks: Vec::new(),
                assets_needed: placed.assets_needed,
                assets_copied: placed.assets_copied,
                from,
                label: String::new(),
                hint: Vec::new(),
                taken,
                sides: HashMap::new(),
            }
        }
        Kind::Matched => {
            let renamed = compose::rename_to_ours(ours, theirs);
            run(ours, &renamed, None, kind, taken, from)
        }
        _ => run(ours, theirs, base.as_ref(), kind, taken, from),
    };
    result.label = label;
    result
}

fn from_id(doc: &Document) -> String {
    doc.meta
        .lineage
        .as_ref()
        .map(|l| l.drawing_id.clone())
        .unwrap_or_default()
}

/// Gives theirs' additions a fresh id where ours has the same id with different content (two forks each
/// created rect-12). Their references follow, so their arrows stay bound to their own element.
fn rename_additions(
    ours: &Document,
    theirs: &Document,
    base: Option<&Base>,
    taken: &mut HashSet<String>,
) -> Document {
    let ours_by_id: HashMap<&str, &Element> =
        ours.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut map: HashMap<String, String> = HashMap::new();
    for t in &theirs.elements {
        let Some(o) = ours_by_id.get(t.id.as_str()) else {
            continue;
        };
        let in_base = base.is_some_and(|b| b.hashes.contains_key(&t.id));
        if !in_base && hash::element(o) != hash::element(t) {
            map.insert(t.id.clone(), compose::fresh_id(&t.id, taken));
        }
    }
    let mut renamed = theirs.clone();
    if map.is_empty() {
        return renamed;
    }
    for e in &mut renamed.elements {
        if let Some(new) = map.get(&e.id) {
            e.id = new.clone();
        }
    }
    references::remap_ids(
        &mut renamed.elements,
        &IdMap {
            elements: map,
            ..IdMap::default()
        },
    );
    renamed
}

fn run(
    ours: &Document,
    theirs_in: &Document,
    base: Option<&Base>,
    kind: Kind,
    mut taken: HashSet<String>,
    from: String,
) -> MergeResult {
    let theirs = if kind == Kind::ThreeWay {
        rename_additions(ours, theirs_in, base, &mut taken)
    } else {
        theirs_in.clone()
    };
    let mut built = elements(ours, &theirs, base);
    let mut applied = std::mem::take(&mut built.changes);
    let (meta, meta_changes, meta_extra) = meta_merge(ours, &theirs, base);
    let uses = library_uses(built.auto.values());
    let (library, lib_changes, lib_extra) = library_merge(ours, &theirs, base, &uses);
    applied.extend(meta_changes);
    applied.extend(lib_changes);
    let (assets_needed, assets_copied) = compose::assets(ours, &theirs);

    let mut doc = ours.clone();
    doc.meta = meta;
    doc.elements = built
        .order
        .iter()
        .filter_map(|id| built.auto.get(id).cloned())
        .collect();
    doc.requires = ours.requires.union(&theirs.requires).cloned().collect();
    rebuild_library(&mut doc, library);
    repair_library_refs(&mut doc);
    compose::copy_assets(&mut doc, &theirs, &assets_copied);

    let mut extras = meta_extra;
    extras.extend(lib_extra);
    let hunks = build_hunks(ours, &theirs, base, &built, extras);
    let order_hint: Vec<String> = theirs.elements.iter().map(|e| e.id.clone()).collect();
    MergeResult {
        auto: doc.clone(),
        doc,
        kind,
        applied,
        hunks,
        assets_needed,
        assets_copied,
        from,
        hint: order_hint,
        taken,
        sides: built.sides,
        label: String::new(),
    }
}

#[allow(clippy::large_enum_variant)] // Built and matched once per element; boxing it would not help.
enum Outcome {
    /// The element that stands (None: deleted), and the fields that changed.
    Take(Option<Element>, Vec<String>),
    /// Both sides changed it differently: the reason, and the fields if known.
    Conflict(&'static str, Vec<String>),
}

struct Pending {
    reason: String,
    fields: Vec<String>,
}

/// The element-level result of the merge, before hunks are grouped.
struct Built {
    auto: HashMap<String, Element>,
    order: Vec<String>,
    conflicts: Vec<(String, Pending)>,
    /// (element, the element it points at) where the target is gone from the result.
    links: Vec<(String, String)>,
    sides: HashMap<String, Sides>,
    changes: Vec<Change>,
}

fn what_of<T: PartialEq>(before: Option<&T>, after: Option<&T>) -> Option<What> {
    match (before, after) {
        (None, None) => None,
        (Some(a), Some(b)) if a == b => None,
        (Some(_), Some(_)) => Some(What::Changed),
        (None, Some(_)) => Some(What::Added),
        (Some(_), None) => Some(What::Deleted),
    }
}

fn elements(ours: &Document, theirs: &Document, base: Option<&Base>) -> Built {
    let o_map: HashMap<&str, &Element> = ours.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let t_map: HashMap<&str, &Element> =
        theirs.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let base_map: HashMap<&str, &Element> = base.map(|b| b.elements()).unwrap_or_default();
    let o_hash: HashMap<&str, String> = ours
        .elements
        .iter()
        .map(|e| (e.id.as_str(), hash::element(e)))
        .collect();
    let t_hash: HashMap<&str, String> = theirs
        .elements
        .iter()
        .map(|e| (e.id.as_str(), hash::element(e)))
        .collect();

    let mut ids: Vec<String> = ours.elements.iter().map(|e| e.id.clone()).collect();
    let ours_set: HashSet<&str> = o_map.keys().copied().collect();
    for e in &theirs.elements {
        if !ours_set.contains(e.id.as_str()) {
            ids.push(e.id.clone());
        }
    }

    let mut built = Built {
        auto: HashMap::new(),
        order: Vec::new(),
        conflicts: Vec::new(),
        links: Vec::new(),
        sides: HashMap::new(),
        changes: Vec::new(),
    };
    for id in &ids {
        let o = o_map.get(id.as_str()).copied();
        let t = t_map.get(id.as_str()).copied();
        let b_el = base_map.get(id.as_str()).copied();
        let b_hash = base.and_then(|x| x.hashes.get(id)).map(String::as_str);
        let o_h = o_hash.get(id.as_str()).map(String::as_str);
        let t_h = t_hash.get(id.as_str()).map(String::as_str);
        built.sides.insert(
            id.clone(),
            Sides {
                base: b_el.cloned(),
                ours: o.cloned(),
                theirs: t.cloned(),
            },
        );
        let outcome = match rules::rule(b_hash, o_h, t_h) {
            Rule::Same | Rule::Ours => Outcome::Take(o.cloned(), Vec::new()),
            Rule::Theirs => Outcome::Take(t.cloned(), Vec::new()),
            Rule::ConflictBoth => match (o, t, b_el) {
                (Some(o), Some(t), Some(b)) => field_merge(b, o, t),
                _ => Outcome::Conflict("both-changed", Vec::new()),
            },
            Rule::DeletedHere => Outcome::Conflict("deleted-here-changed-there", Vec::new()),
            Rule::ChangedHere => Outcome::Conflict("changed-here-deleted-there", Vec::new()),
        };
        match outcome {
            Outcome::Take(x, fields) => {
                if let Some(what) = what_of(o, x.as_ref()) {
                    built.changes.push(Change {
                        id: id.clone(),
                        what,
                        fields,
                    });
                }
                if let Some(x) = x {
                    built.auto.insert(id.clone(), x);
                }
            }
            Outcome::Conflict(reason, fields) => {
                built.conflicts.push((
                    id.clone(),
                    Pending {
                        reason: reason.to_string(),
                        fields,
                    },
                ));
                if let Some(o) = o {
                    built.auto.insert(id.clone(), o.clone());
                }
            }
        }
    }

    // References to elements that are gone from the result (section 5, "references").
    let mut dangling: Vec<(String, Field, String)> = Vec::new();
    for id in &ids {
        if let Some(e) = built.auto.get(id) {
            for (field, target) in references::references(e) {
                if field.targets_element() && !built.auto.contains_key(&target) {
                    dangling.push((id.clone(), field, target));
                }
            }
        }
    }
    let exists = |target: &str| o_map.contains_key(target) || t_map.contains_key(target);
    for (id, field, target) in dangling {
        if !exists(&target) {
            continue; // Nothing ever had it: the sweep below drops the reference.
        }
        built.links.push((id.clone(), target.clone()));
        if !built.conflicts.iter().any(|(c, _)| *c == id) {
            built.conflicts.push((
                id.clone(),
                Pending {
                    reason: "dangling-reference".into(),
                    fields: vec![field.path().to_string()],
                },
            ));
            // The default is ours: a theirs-only addition has none.
            match o_map.get(id.as_str()) {
                Some(o) => {
                    built.auto.insert(id.clone(), (*o).clone());
                }
                None => {
                    built.auto.remove(&id);
                }
            }
        }
    }
    // A target one side removed while the other kept it is a conflict too, so the reference can come back.
    let link_targets: Vec<String> = built.links.iter().map(|(_, t)| t.clone()).collect();
    for target in link_targets {
        let conflicted = built.conflicts.iter().any(|(c, _)| *c == target);
        if !built.auto.contains_key(&target) && !conflicted {
            built.conflicts.push((
                target,
                Pending {
                    reason: "deleted-here-kept-there".into(),
                    fields: Vec::new(),
                },
            ));
        }
    }
    // Whatever still points at nothing in the result loses that reference.
    for id in &ids {
        let Some(e) = built.auto.get(id).cloned() else {
            continue;
        };
        let mut fixed = e.clone();
        for (field, target) in references::references(&e) {
            if field.targets_element() && !built.auto.contains_key(&target) {
                clear_ref(&mut fixed, field, &target);
            }
        }
        if fixed != e {
            built.auto.insert(id.clone(), fixed);
        }
    }

    let present: HashSet<String> = built.auto.keys().cloned().collect();
    let theirs_ids: Vec<String> = theirs.elements.iter().map(|e| e.id.clone()).collect();
    let ours_ids: Vec<String> = ours.elements.iter().map(|e| e.id.clone()).collect();
    built.order = order::merge_order(
        &ours_ids,
        &theirs_ids,
        base.map(|b| b.order.as_slice()),
        &present,
    );
    built
}

fn clear_ref(e: &mut Element, field: Field, target: &str) {
    match field {
        Field::Parent => {
            if e.parent.as_deref() == Some(target) {
                e.parent = None;
            }
        }
        Field::BindingStart => {
            if let Some(b) = e.bindings.as_mut()
                && b.start_id.as_deref() == Some(target)
            {
                b.start_id = None;
            }
        }
        Field::BindingEnd => {
            if let Some(b) = e.bindings.as_mut()
                && b.end_id.as_deref() == Some(target)
            {
                b.end_id = None;
            }
        }
        _ => {}
    }
    if e.bindings
        .as_ref()
        .is_some_and(|b| b.start_id.is_none() && b.end_id.is_none())
    {
        e.bindings = None;
    }
}

/// Both sides changed one element: merged field by field when the base snapshot has it.
fn field_merge(base: &Element, ours: &Element, theirs: &Element) -> Outcome {
    let (fb, fo, ft) = (flat(base), flat(ours), flat(theirs));
    let (merged, conflicts) = keys::merge_map(Some(&fb), &fo, &ft);
    if !conflicts.is_empty() {
        return Outcome::Conflict("both-changed", conflicts);
    }
    let changed: Vec<String> = ft
        .iter()
        .filter(|(k, v)| fb.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .collect();
    match unflat(&merged) {
        Some(e) => Outcome::Take(Some(e), changed),
        None => Outcome::Conflict("both-changed", Vec::new()),
    }
}

/// An element as one map: x, y, w and h are one "geometry" field, and style is one key per style field.
fn flat(e: &Element) -> Map<String, Value> {
    let mut out = Map::new();
    if let Ok(Value::Object(map)) = serde_json::to_value(e) {
        for (key, value) in map {
            if matches!(key.as_str(), "x" | "y" | "w" | "h") {
                continue;
            }
            if key == "style" {
                if let Value::Object(style) = value {
                    for (k, v) in style {
                        out.insert(format!("style.{k}"), v);
                    }
                }
            } else {
                out.insert(key, value);
            }
        }
    }
    out.insert("geometry".into(), serde_json::json!([e.x, e.y, e.w, e.h]));
    out
}

fn unflat(map: &Map<String, Value>) -> Option<Element> {
    let mut obj = Map::new();
    let mut style = Map::new();
    for (key, value) in map {
        if key == "geometry" {
            let a = value.as_array()?;
            for (name, at) in [("x", 0), ("y", 1), ("w", 2), ("h", 3)] {
                obj.insert(name.to_string(), a.get(at)?.clone());
            }
        } else if let Some(name) = key.strip_prefix("style.") {
            style.insert(name.to_string(), value.clone());
        } else {
            obj.insert(key.clone(), value.clone());
        }
    }
    obj.insert("style".into(), Value::Object(style));
    serde_json::from_value(Value::Object(obj)).ok()
}

fn meta_map(meta: &Meta) -> Map<String, Value> {
    let mut m = match serde_json::to_value(meta) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    m.remove("lineage");
    m
}

/// The meta, key by key. The lineage is kept as ours.
fn meta_merge(
    ours: &Document,
    theirs: &Document,
    base: Option<&Base>,
) -> (Meta, Vec<Change>, Vec<Extra>) {
    let om = meta_map(&ours.meta);
    let tm = meta_map(&theirs.meta);
    let (merged, conflicts) = match base {
        Some(b) => match &b.doc {
            Some(d) => keys::merge_map(Some(&meta_map(&d.meta)), &om, &tm),
            None => {
                if hash::value(&Value::Object(om.clone())) == b.meta {
                    (tm.clone(), Vec::new())
                } else if hash::value(&Value::Object(tm.clone())) == b.meta {
                    (om.clone(), Vec::new())
                } else {
                    keys::merge_map(None, &om, &tm)
                }
            }
        },
        None => keys::merge_map(None, &om, &tm),
    };
    let mut changes = Vec::new();
    let all: BTreeSet<&String> = om.keys().chain(merged.keys()).collect();
    for k in all {
        if let Some(what) = what_of(om.get(k), merged.get(k)) {
            changes.push(Change {
                id: format!("meta.{k}"),
                what,
                fields: Vec::new(),
            });
        }
    }
    let extras = conflicts
        .iter()
        .map(|k| Extra {
            key: format!("meta.{k}"),
            ours: om.get(k).cloned(),
            theirs: tm.get(k).cloned(),
        })
        .collect();
    let mut full = merged;
    if let Some(l) = serde_json::to_value(&ours.meta)
        .ok()
        .and_then(|v| v.get("lineage").cloned())
    {
        full.insert("lineage".into(), l);
    }
    let meta =
        serde_json::from_value::<Meta>(Value::Object(full)).unwrap_or_else(|_| ours.meta.clone());
    (meta, changes, extras)
}

/// The library as keyed entries, in order: components, tokens, named styles.
fn library_entries(doc: &Document) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for c in &doc.components {
        out.push((
            format!("component:{}", c.id),
            serde_json::to_value(c).unwrap_or(Value::Null),
        ));
    }
    for t in &doc.tokens {
        out.push((
            format!("token:{}", t.name),
            serde_json::to_value(t).unwrap_or(Value::Null),
        ));
    }
    for s in &doc.named_styles {
        out.push((
            format!("style:{}", s.id),
            serde_json::to_value(s).unwrap_or(Value::Null),
        ));
    }
    out
}

/// The library keys ("component:<id>", "style:<id>") that some element of the result points at.
fn library_uses<'a>(elements: impl Iterator<Item = &'a Element>) -> HashSet<String> {
    let mut out = HashSet::new();
    for e in elements {
        for (field, target) in references::references(e) {
            match field {
                Field::ComponentMaster => {
                    out.insert(format!("component:{target}"));
                }
                Field::StyleRef => {
                    out.insert(format!("style:{target}"));
                }
                _ => {}
            }
        }
    }
    out
}

/// An element whose master or named style is no longer in the drawing keeps its look and loses the link
/// (as deleting a master does). Only a master or style that a merge removed can reach this, and the
/// library conflict says so (docs/next/collab-finish.md, Track B item 4).
fn repair_library_refs(doc: &mut Document) {
    let masters: HashSet<String> = doc.components.iter().map(|m| m.id.clone()).collect();
    let styles: HashSet<String> = doc.named_styles.iter().map(|s| s.id.clone()).collect();
    let mut detach = Vec::new();
    let mut unstyle = Vec::new();
    for e in &doc.elements {
        if let Some(link) = &e.component
            && !masters.contains(&link.master_id)
        {
            detach.push(e.id.clone());
        }
        if let Some(style) = &e.style_ref
            && !styles.contains(style)
        {
            unstyle.push(e.id.clone());
        }
    }
    for id in detach {
        if crate::components::detach_instance(doc, &id).is_err()
            && let Some(e) = doc.elements.iter_mut().find(|e| e.id == id)
        {
            e.component = None;
        }
    }
    if !unstyle.is_empty() {
        crate::components::clear_style_ref(doc, &unstyle);
    }
}

fn library_merge(
    ours: &Document,
    theirs: &Document,
    base: Option<&Base>,
    uses: &HashSet<String>,
) -> (Vec<(String, Value)>, Vec<Change>, Vec<Extra>) {
    let oe = library_entries(ours);
    let te = library_entries(theirs);
    let ov: HashMap<String, Value> = oe.iter().cloned().collect();
    let tv: HashMap<String, Value> = te.iter().cloned().collect();
    let mut keys_order: Vec<String> = oe.iter().map(|(k, _)| k.clone()).collect();
    for (k, _) in &te {
        if !ov.contains_key(k) {
            keys_order.push(k.clone());
        }
    }
    let mut out = Vec::new();
    let mut changes = Vec::new();
    let mut extras = Vec::new();
    for key in keys_order {
        let (o, t) = (ov.get(&key), tv.get(&key));
        let b_hash = base.and_then(|b| b.library.get(&key)).map(String::as_str);
        let o_h = o.map(hash::value);
        let t_h = t.map(hash::value);
        let (chosen, conflict) = match rules::rule(b_hash, o_h.as_deref(), t_h.as_deref()) {
            Rule::Same | Rule::Ours => (o.cloned(), false),
            Rule::Theirs => (t.cloned(), false),
            _ => (o.cloned(), true),
        };
        // A master or style one side removed while elements still point at it is a conflict, kept by default.
        let (chosen, conflict) =
            if !conflict && chosen.is_none() && (o.is_some() || t.is_some()) && uses.contains(&key)
            {
                (o.cloned(), true)
            } else {
                (chosen, conflict)
            };
        if conflict {
            extras.push(Extra {
                key: key.clone(),
                ours: o.cloned(),
                theirs: t.cloned(),
            });
        } else if let Some(what) = what_of(o, chosen.as_ref()) {
            changes.push(Change {
                id: key.clone(),
                what,
                fields: Vec::new(),
            });
        }
        if let Some(v) = chosen {
            out.push((key, v));
        }
    }
    (out, changes, extras)
}

fn rebuild_library(doc: &mut Document, entries: Vec<(String, Value)>) {
    doc.components.clear();
    doc.tokens.clear();
    doc.named_styles.clear();
    for (key, value) in entries {
        if key.starts_with("component:") {
            if let Ok(c) = serde_json::from_value::<ComponentMaster>(value) {
                doc.components.push(c);
            }
        } else if key.starts_with("token:") {
            if let Ok(t) = serde_json::from_value::<DesignToken>(value) {
                doc.tokens.push(t);
            }
        } else if key.starts_with("style:")
            && let Ok(s) = serde_json::from_value::<NamedStyle>(value)
        {
            doc.named_styles.push(s);
        }
    }
}

fn union_find_root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn union_sets(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (union_find_root(parent, a), union_find_root(parent, b));
    if ra != rb {
        parent[rb] = ra;
    }
}

/// The box of a hunk: the bounds of every member on every side it has, grown by the margin of section 7.
fn hunk_area(
    members: &BTreeMap<String, Sides>,
    ours: &Document,
    theirs: &Document,
    base: Option<&Document>,
) -> [f32; 4] {
    let mut boxes = Vec::new();
    for s in members.values() {
        if let (Some(e), Some(d)) = (&s.base, base) {
            boxes.push(element_bounds(d, e));
        }
        if let Some(e) = &s.ours {
            boxes.push(element_bounds(ours, e));
        }
        if let Some(e) = &s.theirs {
            boxes.push(element_bounds(theirs, e));
        }
    }
    match union_all(boxes) {
        Some(u) => {
            let mx = (u[2] * 0.1).max(32.0);
            let my = (u[3] * 0.1).max(32.0);
            [u[0] - mx, u[1] - my, u[2] + 2.0 * mx, u[3] + 2.0 * my]
        }
        None => [0.0; 4],
    }
}

fn build_hunks(
    ours: &Document,
    theirs: &Document,
    base: Option<&Base>,
    built: &Built,
    extras: Vec<Extra>,
) -> Vec<Hunk> {
    let base_doc = base.and_then(|b| b.doc.as_ref());
    let conflict_ids: Vec<String> = built.conflicts.iter().map(|(id, _)| id.clone()).collect();
    let index: HashMap<String, usize> = conflict_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), i))
        .collect();
    let mut parent: Vec<usize> = (0..conflict_ids.len()).collect();

    // Conflicts that link (a reference) or share a group are one hunk.
    for (a, b) in &built.links {
        if let (Some(&i), Some(&j)) = (index.get(a), index.get(b)) {
            union_sets(&mut parent, i, j);
        }
    }
    let side_groups = |id: &str| -> Vec<String> {
        let Some(s) = built.sides.get(id) else {
            return Vec::new();
        };
        [&s.base, &s.ours, &s.theirs]
            .iter()
            .filter_map(|e| e.as_ref().and_then(|e| e.group.clone()))
            .collect()
    };
    let mut by_group: HashMap<String, usize> = HashMap::new();
    for (i, id) in conflict_ids.iter().enumerate() {
        for g in side_groups(id) {
            match by_group.get(&g) {
                Some(&j) => union_sets(&mut parent, i, j),
                None => {
                    by_group.insert(g, i);
                }
            }
        }
    }

    // Elements that touch a conflict (bound to it, or in its group) are shown with it.
    let mut related: HashMap<String, usize> = HashMap::new();
    for (i, id) in conflict_ids.iter().enumerate() {
        let Some(s) = built.sides.get(id) else {
            continue;
        };
        for e in [&s.base, &s.ours, &s.theirs].into_iter().flatten() {
            for (_, target) in references::references(e) {
                if !index.contains_key(&target) && built.sides.contains_key(&target) {
                    related.entry(target).or_insert(i);
                }
            }
        }
    }
    for (id, sides) in &built.sides {
        if index.contains_key(id) {
            continue;
        }
        for e in [&sides.base, &sides.ours, &sides.theirs]
            .into_iter()
            .flatten()
        {
            for (_, target) in references::references(e) {
                if let Some(&j) = index.get(&target) {
                    related.entry(id.clone()).or_insert(j);
                }
            }
            if let Some(g) = &e.group
                && let Some(&j) = by_group.get(g)
            {
                related.entry(id.clone()).or_insert(j);
            }
        }
    }

    let mut hunks: Vec<Hunk> = Vec::new();
    let mut root_hunk: HashMap<usize, usize> = HashMap::new();
    for i in 0..conflict_ids.len() {
        let r = union_find_root(&mut parent, i);
        let h = *root_hunk.entry(r).or_insert_with(|| {
            hunks.push(Hunk {
                id: String::new(),
                kind: HunkKind::Conflict,
                reason: String::new(),
                ids: Vec::new(),
                fields: Vec::new(),
                members: BTreeMap::new(),
                extra: Vec::new(),
                area: [0.0; 4],
                choice: None,
            });
            hunks.len() - 1
        });
        let (id, pending) = &built.conflicts[i];
        let hunk = &mut hunks[h];
        hunk.ids.push(id.clone());
        if !hunk.reason.split(", ").any(|r| r == pending.reason) {
            if !hunk.reason.is_empty() {
                hunk.reason.push_str(", ");
            }
            hunk.reason.push_str(&pending.reason);
        }
        for f in &pending.fields {
            if !hunk.fields.contains(f) {
                hunk.fields.push(f.clone());
            }
        }
        if let Some(s) = built.sides.get(id) {
            hunk.members.insert(id.clone(), s.clone());
        }
    }
    for (id, &j) in &related {
        let r = union_find_root(&mut parent, j);
        if let Some(&h) = root_hunk.get(&r)
            && let Some(s) = built.sides.get(id)
        {
            hunks[h]
                .members
                .entry(id.clone())
                .or_insert_with(|| s.clone());
        }
    }

    // Two additions that overlap in space: flagged, both kept.
    if let Some(b) = base {
        let in_conflict: HashSet<&str> = conflict_ids.iter().map(String::as_str).collect();
        let base_ids: HashSet<&str> = b.hashes.keys().map(String::as_str).collect();
        let ours_ids: HashSet<&str> = ours.elements.iter().map(|e| e.id.as_str()).collect();
        let theirs_ids: HashSet<&str> = theirs.elements.iter().map(|e| e.id.as_str()).collect();
        let fresh = |id: &str, here: &HashSet<&str>, there: &HashSet<&str>| {
            here.contains(id)
                && !there.contains(id)
                && !base_ids.contains(id)
                && built.auto.contains_key(id)
                && !in_conflict.contains(id)
        };
        let ours_added: Vec<&Element> = ours
            .elements
            .iter()
            .filter(|e| fresh(&e.id, &ours_ids, &theirs_ids))
            .collect();
        let theirs_added: Vec<&Element> = theirs
            .elements
            .iter()
            .filter(|e| fresh(&e.id, &theirs_ids, &ours_ids))
            .collect();
        for t in &theirs_added {
            for o in &ours_added {
                let (a, c) = (element_bounds(ours, o), element_bounds(theirs, t));
                if overlap_area(a, c) > 0.0 {
                    let mut members = BTreeMap::new();
                    for id in [&o.id, &t.id] {
                        if let Some(s) = built.sides.get(id) {
                            members.insert(id.clone(), s.clone());
                        }
                    }
                    hunks.push(Hunk {
                        id: String::new(),
                        kind: HunkKind::Overlap,
                        reason: "overlap".into(),
                        ids: vec![o.id.clone(), t.id.clone()],
                        fields: Vec::new(),
                        area: hunk_area(&members, ours, theirs, base_doc),
                        members,
                        extra: Vec::new(),
                        choice: None,
                    });
                }
            }
        }
    }

    for hunk in &mut hunks {
        hunk.area = hunk_area(&hunk.members, ours, theirs, base_doc);
    }
    for x in extras {
        let reason = if x.key.starts_with("meta.") {
            "meta"
        } else {
            "library"
        };
        hunks.push(Hunk {
            id: String::new(),
            kind: HunkKind::Conflict,
            reason: reason.into(),
            ids: Vec::new(),
            fields: Vec::new(),
            members: BTreeMap::new(),
            extra: vec![x],
            area: [0.0; 4],
            choice: None,
        });
    }
    for (n, hunk) in hunks.iter_mut().enumerate() {
        hunk.id = (n + 1).to_string();
    }
    hunks
}

/// The document with a hunk's choice applied: decided elements replaced, theirs' meta and library
/// entries written where chosen.
fn apply_choice(
    doc: &mut Document,
    hunk: &Hunk,
    choice: &Choice,
    hint: &[String],
    taken: &mut HashSet<String>,
) {
    let mut versions: Vec<(String, String, Option<Element>)> = Vec::new();
    match choice {
        Choice::Elements(list) => {
            for id in &hunk.ids {
                let v = list.iter().find(|e| &e.id == id).cloned();
                versions.push((id.clone(), id.clone(), v));
            }
            for e in list {
                if !hunk.ids.contains(&e.id) {
                    versions.push((e.id.clone(), e.id.clone(), Some(e.clone())));
                }
            }
        }
        Choice::Ours | Choice::Theirs | Choice::Both => {
            let mut renamed: HashMap<String, String> = HashMap::new();
            let mut copies: Vec<(String, Element)> = Vec::new();
            for id in &hunk.ids {
                let Some(s) = hunk.members.get(id) else {
                    continue;
                };
                match choice {
                    Choice::Ours => versions.push((id.clone(), id.clone(), s.ours.clone())),
                    Choice::Theirs => versions.push((id.clone(), id.clone(), s.theirs.clone())),
                    _ => match (&s.ours, &s.theirs) {
                        (Some(o), Some(t)) if o != t => {
                            versions.push((id.clone(), id.clone(), Some(o.clone())));
                            let fresh = compose::fresh_id(id, taken);
                            renamed.insert(id.clone(), fresh.clone());
                            let mut copy = t.clone();
                            copy.id = fresh;
                            copies.push((id.clone(), copy));
                        }
                        (Some(o), _) => versions.push((id.clone(), id.clone(), Some(o.clone()))),
                        (None, t) => versions.push((id.clone(), id.clone(), t.clone())),
                    },
                }
            }
            if !copies.is_empty() {
                let mut only: Vec<Element> = copies.iter().map(|(_, e)| e.clone()).collect();
                references::remap_ids(
                    &mut only,
                    &IdMap {
                        elements: renamed,
                        ..IdMap::default()
                    },
                );
                for (e, (origin, _)) in only.into_iter().zip(copies.iter()) {
                    versions.push((origin.clone(), e.id.clone(), Some(e)));
                }
            }
        }
    }
    for (origin, id, version) in versions {
        let at = doc.elements.iter().position(|e| e.id == id);
        match (at, version) {
            (Some(i), Some(e)) => doc.elements[i] = e,
            (Some(i), None) => {
                doc.elements.remove(i);
            }
            (None, Some(e)) => insert_near(doc, &origin, e, hint),
            (None, None) => {}
        }
    }
    if matches!(choice, Choice::Theirs) {
        for x in &hunk.extra {
            apply_extra(doc, x, Side::Theirs);
        }
    }
}

/// Places an element brought back by a choice just after the element that came before it in theirs.
fn insert_near(doc: &mut Document, origin: &str, e: Element, hint: &[String]) {
    let at = match hint.iter().position(|id| id == origin) {
        None => doc.elements.len(),
        Some(i) => hint[..i]
            .iter()
            .rev()
            .find_map(|prev| doc.elements.iter().position(|d| &d.id == prev))
            .map_or(0, |p| p + 1),
    };
    doc.elements.insert(at, e);
}

fn apply_extra(doc: &mut Document, extra: &Extra, side: Side) {
    let value = match side {
        Side::Ours => &extra.ours,
        Side::Theirs => &extra.theirs,
    };
    if let Some(key) = extra.key.strip_prefix("meta.") {
        let mut meta = serde_json::to_value(&doc.meta).unwrap_or(Value::Null);
        if let Value::Object(map) = &mut meta {
            match value {
                Some(v) => {
                    map.insert(key.to_string(), v.clone());
                }
                None => {
                    map.remove(key);
                }
            }
        }
        if let Ok(m) = serde_json::from_value::<Meta>(meta) {
            doc.meta = m;
        }
        return;
    }
    let mut entries = library_entries(doc);
    let at = entries.iter().position(|(k, _)| *k == extra.key);
    match (at, value) {
        (Some(i), Some(v)) => entries[i].1 = v.clone(),
        (Some(i), None) => {
            entries.remove(i);
        }
        (None, Some(v)) => entries.push((extra.key.clone(), v.clone())),
        (None, None) => {}
    }
    rebuild_library(doc, entries);
}

fn materialize(result: &MergeResult) -> Document {
    let mut doc = result.auto.clone();
    let mut taken = result.taken.clone();
    for hunk in &result.hunks {
        if let Some(choice) = &hunk.choice {
            apply_choice(&mut doc, hunk, choice, &result.hint, &mut taken);
        }
    }
    unlink_missing_tables(&mut doc, &result.hunks);
    repair_library_refs(&mut doc);
    doc
}

/// A chart whose table the choices removed keeps the table's last rows as its own data, the way a delete
/// unlinks it, so a merge never leaves a link to nothing (docs/next/collab-finish.md, Track B item 4). The
/// rows are those the table had on our side, else theirs, else the base.
fn unlink_missing_tables(doc: &mut Document, hunks: &[Hunk]) {
    let present: HashSet<String> = doc.elements.iter().map(|e| e.id.clone()).collect();
    let last_rows = |id: &str| -> Option<Vec<Vec<String>>> {
        hunks
            .iter()
            .filter_map(|h| h.members.get(id))
            .find_map(|s| {
                [&s.ours, &s.theirs, &s.base]
                    .into_iter()
                    .flatten()
                    .find_map(|e| e.table.as_ref().map(|t| t.rows.clone()))
            })
    };
    for e in doc.elements.iter_mut() {
        let Some(target) = chart_source::linked_table(e) else {
            continue;
        };
        if present.contains(&target) {
            continue;
        }
        let rows = last_rows(&target).unwrap_or_default();
        if let Some(data) = e.chart.as_mut()
            && let Ok(text) = chart_source::unlink_text(&data.text, &rows)
        {
            data.text = text;
        }
    }
}

/// Chooses for one hunk and brings the document up to date.
pub fn resolve(result: &mut MergeResult, hunk_id: &str, choice: Choice) -> Result<(), String> {
    match result.hunks.iter_mut().find(|h| h.id == hunk_id) {
        Some(h) => h.choice = Some(choice),
        None => return Err(format!("There is no hunk {hunk_id}")),
    }
    let doc = materialize(result);
    result.doc = doc;
    Ok(())
}

/// The finished document. Conflicts nobody chose between take the given side; overlaps keep both. The
/// merge is recorded in the drawing's lineage.
pub fn finish(mut result: MergeResult, unresolved: Side) -> Document {
    for hunk in result.hunks.iter_mut() {
        if hunk.kind == HunkKind::Conflict && hunk.choice.is_none() {
            hunk.choice = Some(match unresolved {
                Side::Ours => Choice::Ours,
                Side::Theirs => Choice::Theirs,
            });
        }
    }
    let conflicts = result
        .hunks
        .iter()
        .filter(|h| h.kind == HunkKind::Conflict)
        .count() as u32;
    let mut doc = materialize(&result);
    lineage::record_merge(
        &mut doc,
        &result.from,
        &result.label,
        conflicts,
        lineage::now_ms(),
    );
    if result.kind == Kind::ThreeWay {
        lineage::forget_base(&mut doc);
    }
    doc
}
