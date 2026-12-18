//! Merging another drawing into the open one: the analysis card, the review on the canvas, Edit, the AI
//! merge job, and Apply or Cancel. The engine is src/merge; this file keeps the window's review state.
//! The Store is not changed during a review: the merged result is the preview, Cancel drops it, and Apply
//! makes one commit (one undo step) from the untouched drawing. Edit is the one exception: it holds the
//! working copy in the Store without history, and Done or Cancel puts the drawing back.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use super::jobs::JobState;
use super::{AppState, Modal, Tool};
use crate::ai;
use crate::assets;
use crate::canvas_api::geometry::element_bounds;
use crate::claims::{Area, ClaimState, touches};
use crate::merge::engine::{
    self, Choice, Disposition, Hunk, HunkKind, MergeResult, Options, Side, What,
};
use crate::merge::hash;
use crate::merge::lineage::{self, ForkHow};
use crate::merge::references;
use crate::persistence;
use crate::scene::{Document, Element, Patch, Viewport};
use base64::Engine as _;
use rune::Tx;

/// The title of a review that merges the unconfirmed edits of a reconnecting guest (see collab.rs).
pub const RECONNECT_TITLE: &str = "Your changes while reconnecting";

/// The gap between the Merge panel and the window's right edge.
pub const PANEL_GAP: f32 = 12.0;

/// The width of the Merge panel in a window of width `w`.
pub fn panel_width(w: f32) -> f32 {
    320.0_f32.min((w * 0.42).max(260.0))
}

/// The left edge of the Merge panel in a window of width `w`.
pub fn panel_left(w: f32) -> f32 {
    (w - panel_width(w) - PANEL_GAP).max(0.0)
}

/// Choosing how to merge (Manual vs AI vs Separate), or actively reviewing diffs.
/// Both stages keep the canvas live, pannable, and zoomable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Choosing,
    Reviewing,
}

/// Which rows the Merge panel lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Conflicts,
    Theirs,
    Ours,
}

/// How a box was decided when it is not simply ours, theirs or both.
#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    /// The AI merge job's answer, with its one-line explanation.
    Ai(String),
    /// Edited by hand on the canvas.
    Edited,
}

/// Non-blocking banner shown after a merge completes (including clean / 0-conflict / no-change
/// merges) so the outcome stays visible even after autosave updates the status pill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeNotice {
    pub title: String,
    pub detail: String,
    pub can_undo: bool,
}

/// Edit on the canvas: the box being edited, the drawing as it was before Edit began,
/// the initial working snapshot (to detect changes and reshaped dependents), and any refusal.
pub struct EditSession {
    pub hunk: String,
    pub ours: Document,
    pub initial: Document,
    pub edited: bool,
    pub refusal: Option<String>,
}

/// A merge in progress in this window.
pub struct MergeReview {
    pub stage: Stage,
    /// Compare only: the review shows the differences and cannot apply them.
    pub compare: bool,
    /// Theirs' title, or its file name, as the panel and the history name it.
    pub name: String,
    /// Where theirs was read from; its pictures are copied from beside it.
    pub path: Option<PathBuf>,
    pub theirs: Document,
    pub result: MergeResult,
    pub filter: Filter,
    /// Applied changes the person set back to ours ("Keep ours").
    pub reverts: BTreeSet<String>,
    /// The box being edited on the canvas, while Edit is open.
    pub edit: Option<EditSession>,
    /// The box whose three versions are shown beside it.
    pub compare_hunk: Option<String>,
    /// Temporary hover preview of a choice ("ours", "theirs", "both") on a hunk.
    pub hover_preview: Option<(String, Choice)>,
    /// Expanded clean-change id in the panel to inspect its Ours / Theirs diff.
    pub expanded_change: Option<String>,
    /// Decoded images carried by a pending MCP merge (`meta.lineage.pending.images`).
    pub pending_images: Vec<(String, Vec<u8>)>,
    /// How the decided boxes were decided (AI, Edited); a plain side has no tag.
    pub tags: BTreeMap<String, Tag>,
    /// The AI merge jobs working on boxes: claim to box.
    pub jobs: BTreeMap<u64, String>,
    /// The drawing's view when the merge began: Cancel restores it.
    pub viewport_before: Viewport,
    /// The review's claim: one area, held in this window and in a live room, while the review is open.
    /// None for Compare, or when nothing on the canvas changes.
    pub claim: Option<u64>,
    /// A review opened by a reconnect: how many unconfirmed edits Cancel would drop.
    pub reconnect: Option<usize>,
    /// The claim is given up while an AI merge works on a box (its own claim would block it), and taken
    /// again when no box is left with an AI job.
    pub paused: bool,
    /// The drawings still to review after this one, in order (Merge drawing… of several files).
    pub queue: Vec<PathBuf>,
    /// This drawing's place in the queue: (1-based index, total). None for a single merge.
    pub position: Option<(usize, usize)>,
}

impl MergeReview {
    /// Conflict hunks that have no choice yet.
    pub fn open(&self) -> usize {
        self.result.open_conflicts()
    }

    pub fn conflicts(&self) -> usize {
        self.result
            .hunks
            .iter()
            .filter(|h| h.kind == HunkKind::Conflict)
            .count()
    }

    pub fn overlaps(&self) -> usize {
        self.result
            .hunks
            .iter()
            .filter(|h| h.kind == HunkKind::Overlap)
            .count()
    }

    pub fn hunk(&self, id: &str) -> Option<&Hunk> {
        self.result.hunks.iter().find(|h| h.id == id)
    }
}

/// The base both drawings started from, when theirs (or ours) is a copy of the other and carries the
/// state it was copied from. None: the merge goes two-way.
pub fn merge_base(ours: &Document, theirs: &Document) -> Option<Document> {
    engine::find_base_doc(ours, theirs)
}


/// The name a merge shows for a drawing: its title, else its file name.
pub fn name_of(doc: &Document, path: Option<&Path>) -> String {
    let title = doc.meta.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    path.map(crate::app::files::label)
        .unwrap_or_else(|| "another drawing".into())
}

/// Who made theirs, and how long ago, for the analysis line.
fn origin_of(theirs: &Document) -> Option<String> {
    let fork = theirs.meta.lineage.as_ref()?.fork.as_ref()?;
    let by = if fork.by.trim().is_empty() {
        "someone".to_string()
    } else {
        fork.by.clone()
    };
    let now = lineage::now_ms();
    Some(format!(
        "{by}'s copy from {}",
        crate::app::files::ago(fork.unix_ms / 1000, now / 1000)
    ))
}

/// The line above Review: what kind of merge it is and what it will do.
pub fn analysis_line(review: &MergeReview) -> String {
    let applied = review.result.applied.len();
    let conflicts = review.conflicts();
    let overlaps = review.overlaps();
    match review.result.kind {
        engine::Kind::Unrelated => {
            "Different drawing · it will be placed to the right of this one".into()
        }
        kind => {
            let head = match origin_of(&review.theirs) {
                Some(origin) if kind == engine::Kind::ThreeWay => format!("Same drawing, {origin}"),
                _ if kind == engine::Kind::ThreeWay => "Same drawing".into(),
                _ if kind == engine::Kind::Matched => {
                    "These look like versions of the same drawing".into()
                }
                _ => "Same drawing, no shared history".into(),
            };
            let verb = if applied == 1 { "applies" } else { "apply" };
            let overlap_part = if overlaps > 0 {
                format!(" · {overlaps} overlap{}", plural(overlaps))
            } else {
                String::new()
            };
            format!(
                "{head} · {applied} change{} {verb} cleanly · {conflicts} conflict{}{overlap_part}",
                plural(applied),
                plural(conflicts)
            )
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// The document the review shows: the engine's result (plus any active hover preview) with the
/// person's "Keep ours" reverts applied.
pub fn review_document(review: &MergeReview, ours: &Document) -> Document {
    let mut doc = if let Some((hunk_id, choice)) = &review.hover_preview {
        let mut preview_res = review.result.clone();
        if engine::resolve(&mut preview_res, hunk_id, choice.clone()).is_ok() {
            preview_res.doc
        } else {
            review.result.doc.clone()
        }
    } else {
        review.result.doc.clone()
    };
    apply_reverts(&mut doc, ours, &review.reverts);
    doc
}

/// Puts the ours version back for each id: where it exists in the result it is replaced, else it is
/// inserted at its place in ours.
pub fn apply_reverts(doc: &mut Document, ours: &Document, reverts: &BTreeSet<String>) {
    for id in reverts {
        let Some(original) = ours.elements.iter().position(|e| &e.id == id) else {
            // Added by theirs: it is removed again.
            doc.elements.retain(|e| &e.id != id);
            continue;
        };
        let element = ours.elements[original].clone();
        match doc.elements.iter().position(|e| &e.id == id) {
            Some(at) => doc.elements[at] = element,
            None => {
                let at = original.min(doc.elements.len());
                doc.elements.insert(at, element);
            }
        }
    }
}

/// The prompt for an AI merge of one hunk: its base, ours and theirs elements, the box, and what the
/// answer must look like. The job's answer is read by merge_finish_ai, which refuses anything outside the box.
pub fn ai_prompt(hunk: &Hunk) -> String {
    let side = |pick: fn(&engine::Sides) -> &Option<Element>| {
        hunk.members
            .values()
            .filter_map(|m| pick(m).clone())
            .collect::<Vec<Element>>()
    };
    let payload = serde_json::json!({
        "box": hunk.area,
        "reason": hunk.reason,
        "fields": hunk.fields,
        "base": side(|s| &s.base),
        "ours": side(|s| &s.ours),
        "theirs": side(|s| &s.theirs),
    });
    format!(
        "Merge one conflict in a drawing. Ours and theirs both changed the elements below from the base; \
keep both sides' intent: positions from whoever moved them, text from whoever wrote it. Draw the merged \
elements with the canvas tools, inside \"box\" [x, y, w, h] only, and finish with a one-line summary of \
what you did. Anything outside the box is refused.\n{payload}"
    )
}

/// Whether an element lies inside the box (with half a unit of tolerance).
pub fn inside_box(area: [f32; 4], doc: &Document, e: &Element) -> bool {
    let [bx, by, bw, bh] = area;
    let [x, y, w, h] = element_bounds(doc, e);
    x >= bx - 0.5 && y >= by - 0.5 && x + w <= bx + bw + 0.5 && y + h <= by + bh + 0.5
}

/// The elements an AI job drew for a box, checked: every element inside the box, and nothing outside
/// the box's decided elements changed. Returns the box's new elements.
pub fn check_ai_patch(
    patch: &Patch,
    hunk: &Hunk,
    doc: &Document,
    result: &Document,
) -> Result<Vec<Element>, String> {
    if patch.components.is_some() || patch.tokens.is_some() || patch.named_styles.is_some() {
        return Err("The AI changed the library; that is refused for a box".into());
    }
    for id in &patch.delete_ids {
        if !hunk.ids.contains(id) {
            return Err(format!(
                "The AI removed {id}, which is outside its box; the answer is refused"
            ));
        }
    }
    for e in &patch.upsert_elements {
        if !hunk.ids.contains(&e.id) && result.elements.iter().any(|r| r.id == e.id) {
            return Err(format!(
                "The AI changed {}, which is outside its box; the answer is refused",
                e.id
            ));
        }
        if !inside_box(hunk.area, doc, e) {
            return Err(format!(
                "The AI drew {} outside its box; the answer is refused",
                e.id
            ));
        }
    }
    Ok(patch.upsert_elements.clone())
}

/// The first line of a job's summary, as the box's explanation.
fn one_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if line.is_empty() {
        "AI merge".into()
    } else {
        line.to_string()
    }
}

/// Elements in `doc` that depend on (reference via a targeting field such as connector bindings,
/// parent attachment, or linked chart table) any element in `hunk_ids`, closed transitively.
/// Moving or resizing a hunk element automatically reshapes these dependents, so Edit must allow
/// them to update alongside the hunk's own elements.
fn bound_dependents(doc: &Document, hunk_ids: &[String]) -> HashSet<String> {
    let mut tracked: HashSet<String> = hunk_ids.iter().cloned().collect();
    let mut deps: HashSet<String> = HashSet::new();
    loop {
        let mut added = false;
        for e in &doc.elements {
            if tracked.contains(&e.id) {
                continue;
            }
            let attaches = references::references(e)
                .into_iter()
                .any(|(field, target)| field.targets_element() && tracked.contains(&target));
            if attaches {
                tracked.insert(e.id.clone());
                deps.insert(e.id.clone());
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    deps
}

/// The refusal for an edit on the canvas that touches anything outside the box, or moves an element out
/// of it. None: the edit may stand.
fn edit_refusal(before: &Document, after: &Document, hunk: &Hunk) -> Option<String> {
    let outside = || Some("Only the elements in this box can change".to_string());
    if before.meta != after.meta
        || before.components != after.components
        || before.tokens != after.tokens
        || before.named_styles != after.named_styles
    {
        return outside();
    }
    let deps = bound_dependents(before, &hunk.ids);
    for e in &before.elements {
        if !hunk.ids.contains(&e.id) && !deps.contains(&e.id) {
            match after.elements.iter().find(|a| a.id == e.id) {
                Some(a) if a == e => {}
                _ => return outside(),
            }
        }
    }
    let before_ids: HashSet<&str> = before.elements.iter().map(|e| e.id.as_str()).collect();
    for e in &after.elements {
        let decided = hunk.ids.contains(&e.id) || !before_ids.contains(e.id.as_str());
        if decided && !deps.contains(&e.id) && !inside_box(hunk.area, after, e) {
            return Some("Keep the edits inside the box".into());
        }
    }
    None
}

/// The elements a finished Edit decides for its box: the box's own elements as they now stand,
/// any new element inside the box, and any bound dependent element (such as a connector attached
/// to a moved box shape) that reshaped during the edit. A decided element that was deleted is
/// simply absent.
fn edited_elements(
    working: &Document,
    initial: &Document,
    ours: &Document,
    hunk: &Hunk,
) -> Vec<Element> {
    let ours_ids: HashSet<&str> = ours.elements.iter().map(|e| e.id.as_str()).collect();
    let initial_ids: HashSet<&str> = initial.elements.iter().map(|e| e.id.as_str()).collect();
    let deps = bound_dependents(initial, &hunk.ids);
    working
        .elements
        .iter()
        .filter(|e| {
            if hunk.ids.contains(&e.id) {
                return true;
            }
            if !ours_ids.contains(e.id.as_str())
                && !initial_ids.contains(e.id.as_str())
                && inside_box(hunk.area, working, e)
            {
                return true;
            }
            if deps.contains(&e.id) {
                return initial
                    .elements
                    .iter()
                    .find(|i| i.id == e.id)
                    .is_some_and(|i| i != *e);
            }
            false
        })
        .cloned()
        .collect()
}

/// The viewport that fits a world rect `[x, y, w, h]` into the screen rect `[left, top, right, bottom]`,
/// zooming out when it must and never past 1.0x.
pub fn fit_viewport(area: [f32; 4], rect: [f32; 4]) -> Viewport {
    let [x, y, w, h] = area;
    let [l, t, r, b] = rect;
    let zoom = ((r - l) / w.max(1.0))
        .min((b - t) / h.max(1.0))
        .clamp(0.1, 1.0);
    Viewport {
        pan_x: (l + r) / 2.0 - (x + w / 2.0) * zoom,
        pan_y: (t + b) / 2.0 - (y + h / 2.0) * zoom,
        zoom,
    }
}

impl AppState {
    /// Starts a merge of a drawing read from `path`. Clean, blank-canvas, or unrelated merges
    /// auto-apply immediately; merges with conflicts open the non-blocking review panel.
    pub(crate) fn begin_merge(
        &mut self,
        theirs: Document,
        path: Option<PathBuf>,
        compare: bool,
        stage: Stage,
    ) {
        self.begin_merge_as(theirs, path, compare, stage, None, None);
    }

    /// begin_merge with the title and the base chosen by the caller. A reconnect's review is titled, and
    /// based, on the room's last confirmed drawing rather than on the drawing's own lineage.
    pub(super) fn begin_merge_as(
        &mut self,
        mut theirs: Document,
        path: Option<PathBuf>,
        compare: bool,
        stage: Stage,
        title: Option<&str>,
        base: Option<Document>,
    ) {
        if self.merge.is_some() {
            self.error = Some("Finish the merge in progress first: Apply merge or Cancel".into());
            return;
        }
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            self.error = Some(message);
            return;
        }
        // A merge changes the drawing, so a view-only or ended live window refuses it. Compare only reads.
        if !compare && let Some(message) = self.collab.read_only_refusal() {
            self.error = Some(message);
            return;
        }
        self.merge_notice = None;
        if let Some(lineage) = theirs.meta.lineage.as_mut() {
            lineage.pending = None;
        }
        let ours = self.store.document.clone();
        let base = base.or_else(|| engine::find_base_doc(&ours, &theirs));
        let result = engine::merge_with(&ours, &theirs, base.as_ref(), Options::default());
        let disp = engine::disposition(&ours, &result, compare);
        let name = title
            .map(str::to_owned)
            .unwrap_or_else(|| name_of(&theirs, path.as_deref()));
        if disp != Disposition::ReviewRequired {
            self.auto_apply_merge(path, result, disp, &name);
            return;
        }
        // Read-only Compare has no Manual / AI / Separate choice to make: go straight to Reviewing.
        let stage = if compare { Stage::Reviewing } else { stage };
        let default_filter = if result.hunks.is_empty() {
            Filter::All
        } else {
            Filter::Conflicts
        };
        let review = MergeReview {
            stage,
            compare,
            name,
            path,
            theirs,
            result,
            filter: default_filter,
            reverts: BTreeSet::new(),
            edit: None,
            compare_hunk: None,
            hover_preview: None,
            expanded_change: None,
            pending_images: Vec::new(),
            tags: BTreeMap::new(),
            jobs: BTreeMap::new(),
            viewport_before: self.store.document.viewport.clone(),
            claim: None,
            reconnect: None,
            paused: false,
            queue: Vec::new(),
            position: None,
        };
        self.merge = Some(review);
        self.error = None;
        self.modal = Modal::None;
        self.show_merge();
        self.frame_first_box();
        match stage {
            Stage::Choosing => {
                self.status = "Choose Manual merge or AI merge to resolve conflicts".into();
            }
            Stage::Reviewing => {
                if self.is_collab_active() {
                    self.claim_merge();
                }
            }
        }
    }

    /// Auto-applies a blank-canvas, side-by-side unrelated, or clean 0-conflict merge in one undo step.
    fn auto_apply_merge(
        &mut self,
        path: Option<PathBuf>,
        result: MergeResult,
        disp: Disposition,
        name: &str,
    ) {
        if let Err(message) = self.copy_merge_assets(&result, path.as_deref(), &[]) {
            self.error = Some(message);
            return;
        }
        let count = result.applied.len();
        let finished = match disp {
            Disposition::AdoptBlank => result.doc,
            _ => engine::finish(result, Side::Ours),
        };
        if disp == Disposition::CleanAutoApply
            && count == 0
            && finished.elements == self.store.document.elements
            && finished.components == self.store.document.components
            && finished.tokens == self.store.document.tokens
            && finished.named_styles == self.store.document.named_styles
        {
            self.error = None;
            self.status = format!("No conflicts · Already up to date with {name}");
            self.merge_notice = Some(MergeNotice {
                title: "No conflicts · Already up to date".into(),
                detail: format!("{name} has no new changes to merge into this drawing."),
                can_undo: false,
            });
            return;
        }
        let elem_count = finished.elements.len();
        let mut to_commit = finished;
        to_commit.viewport = self.store.document.viewport.clone();
        if self.commit(to_commit) {
            self.error = None;
            let (status, title, detail) = match disp {
                Disposition::AdoptBlank => {
                    if self.canvas_size[0] > 0.0 && self.canvas_size[1] > 0.0 {
                        self.fit(false);
                    }
                    (
                        format!("Added {elem_count} element{} from {name}", plural(elem_count)),
                        format!("No conflicts · Merged {name}"),
                        format!("Added {elem_count} element{} to this drawing.", plural(elem_count)),
                    )
                }
                Disposition::PlaceSeparate => (
                    format!("Placed {name} beside drawing"),
                    format!("No conflicts · Placed {name}"),
                    "Different drawing placed beside yours as a separate group.".into(),
                ),
                _ => (
                    format!(
                        "No conflicts · Merged {name} cleanly · {count} change{}",
                        plural(count)
                    ),
                    format!("No conflicts · Merged {name}"),
                    format!(
                        "{count} change{} applied cleanly with no conflicts.",
                        plural(count)
                    ),
                ),
            };
            self.status = status;
            self.merge_notice = Some(MergeNotice {
                title,
                detail,
                can_undo: true,
            });
        } else if self.error.is_none() {
            self.error = Some(self.status.clone());
        }
    }

    /// Enters Manual merge review from Choosing.
    pub(crate) fn merge_start_manual(&mut self) {
        self.review_merge();
    }

    /// Enters AI merge review from Choosing and runs AI merge on all spatial conflicts.
    pub(crate) fn merge_start_ai(&mut self) {
        self.review_merge();
        self.merge_ai_all();
    }

    /// Opens the review at once (from Choosing or --merge).
    pub(crate) fn review_merge(&mut self) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        review.stage = Stage::Reviewing;
        self.modal = Modal::None;
        self.show_merge();
        if self.is_collab_active() {
            self.claim_merge();
        }
    }

    /// Runs AI merge on every unresolved spatial conflict hunk on demand.
    pub(crate) fn merge_ai_all(&mut self) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        if review.compare || review.edit.is_some() || review.stage != Stage::Reviewing {
            return;
        }
        if self.client.is_none() {
            self.error = Some("AI is offline. Check the MCP port and OpenCode installation.".into());
            return;
        }
        let ids: Vec<String> = review
            .result
            .hunks
            .iter()
            .filter(|h| h.kind == HunkKind::Conflict && h.choice.is_none() && !h.is_non_spatial())
            .map(|h| h.id.clone())
            .collect();
        for id in ids {
            self.merge_ai_hunk(&id);
        }
    }

    /// Brings the review into view when it opens: the first spatial box and applied changes.
    fn frame_first_box(&mut self) {
        if let Some(area) = self.overview_area() {
            self.frame_area(area);
        }
    }

    /// The bounds of the spatial hunks and applied changes, as [x, y, w, h].
    fn overview_area(&self) -> Option<[f32; 4]> {
        let review = self.merge.as_ref()?;
        let mut rects: Vec<[f32; 4]> = review
            .result
            .hunks
            .iter()
            .filter(|h| !h.is_non_spatial() && h.area[2] > 0.0 && h.area[3] > 0.0)
            .map(|h| h.area)
            .collect();
        for change in &review.result.applied {
            if review.reverts.contains(&change.id) {
                continue;
            }
            let found = match change.what {
                What::Added | What::Changed => review
                    .result
                    .doc
                    .elements
                    .iter()
                    .find(|e| e.id == change.id)
                    .map(|e| element_bounds(&review.result.doc, e)),
                What::Deleted => self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == change.id)
                    .map(|e| element_bounds(&self.store.document, e)),
            };
            if let Some([x, y, w, h]) = found {
                rects.push([x, y, w.max(12.0), h.max(12.0)]);
            }
        }
        let left = rects.iter().map(|r| r[0]).fold(f32::MAX, f32::min);
        let top = rects.iter().map(|r| r[1]).fold(f32::MAX, f32::min);
        let right = rects.iter().map(|r| r[0] + r[2]).fold(f32::MIN, f32::max);
        let bottom = rects.iter().map(|r| r[1] + r[3]).fold(f32::MIN, f32::max);
        (!rects.is_empty()).then_some([left, top, right - left, bottom - top])
    }

    /// Pans/fits one box into the canvas left of the Merge panel without zooming in over the user's zoom.
    pub(crate) fn merge_frame_hunk(&mut self, hunk: &str) {
        let Some(h) = self.merge.as_ref().and_then(|r| r.hunk(hunk)) else {
            return;
        };
        if h.is_non_spatial() || h.area[2] <= 0.0 || h.area[3] <= 0.0 {
            return;
        }
        let area = h.area;
        let [w, h_win] = self.canvas_size;
        let (w, h_win) = if w > 0.0 && h_win > 0.0 {
            (w, h_win)
        } else {
            (1200.0, 800.0)
        };
        let left = 24.0;
        let top = 96.0;
        let right = (panel_left(w) - 24.0).max(left + 160.0);
        let bottom = (h_win - 96.0).max(top + 160.0);
        let current_zoom = self.store.document.viewport.zoom;
        let fits_at_current =
            area[0] * current_zoom >= 0.0 && (area[2] * current_zoom <= (right - left))
                && (area[3] * current_zoom <= (bottom - top));
        if fits_at_current && current_zoom > 0.0 {
            // Keep the user's current zoom and centre the box in the unobstructed rect.
            let cx = area[0] + area[2] * 0.5;
            let cy = area[1] + area[3] * 0.5;
            self.store.document.viewport.pan_x = (left + right) * 0.5 - cx * current_zoom;
            self.store.document.viewport.pan_y = (top + bottom) * 0.5 - cy * current_zoom;
            self.settle_view();
            self.sync_preview_view();
        } else {
            self.frame_area(area);
        }
    }

    /// Fits a world rect into the canvas left of the Merge panel, zooming out when it must.
    fn frame_area(&mut self, area: [f32; 4]) {
        let [w, h] = self.canvas_size;
        let (w, h) = if w > 0.0 && h > 0.0 {
            (w, h)
        } else {
            (1200.0, 800.0)
        };
        let left = 24.0;
        let top = 96.0;
        let right = (panel_left(w) - 24.0).max(left + 160.0);
        let bottom = (h - 96.0).max(top + 160.0);
        self.store.document.viewport = fit_viewport(area, [left, top, right, bottom]);
        self.settle_view();
        self.sync_preview_view();
    }

    fn settle_view(&mut self) {
        self.tiles.set_panning(false);
        self.overview_tiles.set_panning(false);
        self.overview_tiles.clear();
        self.camera.snap_tile_zoom(&self.store.document.viewport);
    }

    /// The preview keeps the drawing's view (pan and zoom), so the review shows where the store is.
    fn sync_preview_view(&mut self) {
        let viewport = self.store.document.viewport.clone();
        if let Some(preview) = self.preview.as_mut() {
            preview.viewport = viewport;
        }
    }

    /// Places theirs beside ours as separate content and auto-applies in one undo step.
    pub(crate) fn merge_as_separate(&mut self) {
        let Some(review) = self.merge.take() else {
            return;
        };
        let ours = self.store.document.clone();
        let result = engine::merge_with(&ours, &review.theirs, None, Options { separate: true });
        self.preview = None;
        self.modal = Modal::None;
        let (queue, position) = (review.queue, review.position);
        self.auto_apply_merge(
            review.path,
            result,
            Disposition::PlaceSeparate,
            &review.name,
        );
        self.merge_next_in_queue(queue, position);
    }

    /// Shows the review's document on the canvas and the status of its open conflicts.
    pub(crate) fn show_merge(&mut self) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        // Jobs that have ended no longer hold a box.
        let working: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| j.working())
            .map(|j| j.claim)
            .collect();
        review.jobs.retain(|claim, _| working.contains(claim));
        if review.edit.is_some() {
            return;
        }
        let mut doc = review_document(review, &self.store.document);
        doc.viewport = self.store.document.viewport.clone();
        let open = review.open();
        let (name, compare) = (review.name.clone(), review.compare);
        self.preview = Some(doc);
        // A reconnect's review is named by its title, not "Merging …".
        let lead = if review.reconnect.is_some() {
            ""
        } else {
            "Merging "
        };
        self.status = if compare {
            format!("Comparing with {name} · nothing can be applied")
        } else if open > 0 {
            format!("{lead}{name} · {open} conflict{} to choose", plural(open))
        } else {
            format!("{lead}{name} · ready to apply")
        };
    }

    fn refresh_merge_preview(&mut self) {
        let doc = self
            .merge
            .as_ref()
            .filter(|r| r.edit.is_none())
            .map(|r| review_document(r, &self.store.document));
        if let Some(mut doc) = doc {
            doc.viewport = self.store.document.viewport.clone();
            self.preview = Some(doc);
        }
    }

    /// Ours, theirs or both for one hunk (`side`: "ours", "theirs" or "both").
    pub(crate) fn merge_choose(&mut self, hunk: &str, side: &str) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        if review.compare || review.edit.is_some() {
            return;
        }
        let choice = match side {
            "ours" => Choice::Ours,
            "theirs" => Choice::Theirs,
            _ => Choice::Both,
        };
        review.tags.remove(hunk);
        if let Err(e) = engine::resolve(&mut review.result, hunk, choice) {
            self.error = Some(e);
            return;
        }
        self.refresh_merge_preview();
        self.show_merge();
    }

    /// Chooses ours or theirs for every conflict hunk.
    pub(crate) fn merge_take_all(&mut self, side: &str) {
        let ids: Vec<String> = match self.merge.as_ref() {
            Some(r) if !r.compare && r.edit.is_none() => r
                .result
                .hunks
                .iter()
                .filter(|h| h.kind == HunkKind::Conflict)
                .map(|h| h.id.clone())
                .collect(),
            _ => return,
        };
        for id in ids {
            self.merge_choose(&id, side);
        }
    }

    /// Puts an applied change back to ours (or theirs again).
    pub(crate) fn merge_toggle_revert(&mut self, id: &str) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        if !review.reverts.remove(id) {
            review.reverts.insert(id.to_string());
        }
        self.refresh_merge_preview();
        self.show_merge();
    }

    pub(crate) fn merge_set_filter(&mut self, filter: Filter) {
        if let Some(review) = self.merge.as_mut() {
            review.filter = filter;
        }
    }

    /// Shows or hides the three versions of a box beside it.
    pub(crate) fn merge_toggle_compare(&mut self, hunk: &str) {
        if let Some(review) = self.merge.as_mut() {
            review.compare_hunk = if review.compare_hunk.as_deref() == Some(hunk) {
                None
            } else {
                Some(hunk.to_string())
            };
        }
    }

    /// Closes the box's Compare pictures.
    pub(crate) fn merge_close_compare(&mut self) {
        if let Some(review) = self.merge.as_mut() {
            review.compare_hunk = None;
        }
    }

    /// Sets or clears a temporary hover preview choice on a hunk (when hovering Ours / Theirs / Both).
    pub(crate) fn merge_hover_choice(&mut self, hunk: Option<(&str, &str)>) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        if review.compare || review.edit.is_some() {
            return;
        }
        let next = hunk.map(|(id, side)| {
            let choice = match side {
                "ours" => Choice::Ours,
                "theirs" => Choice::Theirs,
                _ => Choice::Both,
            };
            (id.to_string(), choice)
        });
        if review.hover_preview == next {
            return;
        }
        review.hover_preview = next;
        self.refresh_merge_preview();
    }

    /// Expands or collapses a clean change row in the panel to inspect its Ours / Theirs diff.
    pub(crate) fn merge_toggle_expand_change(&mut self, id: &str) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        review.expanded_change = if review.expanded_change.as_deref() == Some(id) {
            None
        } else {
            Some(id.to_string())
        };
    }

    /// Whether an AI merge job is working on a box.
    pub(crate) fn merge_box_working(&self, hunk: &str) -> bool {
        self.merge.as_ref().is_some_and(|r| {
            r.jobs.iter().any(|(claim, id)| {
                id == hunk && self.jobs.iter().any(|j| j.claim == *claim && j.working())
            })
        })
    }

    /// Edit: the box's elements go on the canvas as the working drawing, with no history, so the normal
    /// tools (select, move, resize, text, style) work on them. Done or Cancel ends it.
    pub(crate) fn merge_begin_edit(&mut self, hunk: &str) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        if review.compare || review.edit.is_some() || review.stage != Stage::Reviewing {
            return;
        }
        if self.merge_box_working(hunk) {
            self.error = Some(format!(
                "The AI is working on box {hunk}: wait for it, or stop it first"
            ));
            return;
        }
        let Some(h) = review.hunk(hunk).cloned() else {
            return;
        };
        let working = review_document(review, &self.store.document);
        let initial = working.clone();
        let editable: Vec<String> = h
            .ids
            .iter()
            .filter(|id| working.elements.iter().any(|e| &e.id == *id))
            .cloned()
            .collect();
        let ours = std::mem::replace(&mut self.store.document, working);
        self.store.revision = self.store.revision.saturating_add(1);
        self.preview = None;
        self.selected = editable;
        self.tool = Tool::Select;
        if let Some(review) = self.merge.as_mut() {
            review.edit = Some(EditSession {
                hunk: hunk.to_string(),
                ours,
                initial,
                edited: false,
                refusal: None,
            });
            review.compare_hunk = None;
        }
        self.merge_frame_hunk(&h.id);
        self.status = format!(
            "Editing box {} on the canvas · Done keeps it, Cancel restores it",
            h.id
        );
    }

    /// Done: the box's elements as they stand become its choice, "Edited". The drawing goes back to ours.
    /// If no edit was made, the box keeps its previous choice instead of being falsely marked Edited.
    pub(crate) fn merge_done_edit(&mut self) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        let Some(session) = review.edit.take() else {
            return;
        };
        let working = std::mem::replace(&mut self.store.document, session.ours);
        self.store.revision = self.store.revision.saturating_add(1);
        self.selected.clear();
        let Some(hunk) = review.hunk(&session.hunk).cloned() else {
            return;
        };
        if !session.edited {
            self.refresh_merge_preview();
            self.show_merge();
            self.status = format!("No changes made to box {}", hunk.id);
            return;
        }
        let elements = edited_elements(&working, &session.initial, &self.store.document, &hunk);
        if let Err(e) = engine::resolve(&mut review.result, &hunk.id, Choice::Elements(elements)) {
            self.error = Some(e);
            return;
        }
        review.tags.insert(hunk.id.clone(), Tag::Edited);
        self.status = format!("Box {} edited by hand", hunk.id);
        self.refresh_merge_preview();
        self.show_merge();
    }

    /// Cancel of an edit: the drawing goes back to ours, and the box keeps its choice.
    pub(crate) fn merge_cancel_edit(&mut self) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        let Some(session) = review.edit.take() else {
            return;
        };
        self.store.document = session.ours;
        self.store.revision = self.store.revision.saturating_add(1);
        self.selected.clear();
        self.status = "Edit cancelled".into();
        self.show_merge();
    }

    /// A commit while Edit is open: only what the box may hold can change. Returns whether it stood.
    pub(crate) fn merge_edit_commit(&mut self, document: Document) -> bool {
        let Some(hunk) = self
            .merge
            .as_ref()
            .and_then(|r| r.edit.as_ref().and_then(|s| r.hunk(&s.hunk).cloned()))
        else {
            return false;
        };
        if let Some(message) = edit_refusal(&self.store.document, &document, &hunk) {
            if let Some(session) = self.merge.as_mut().and_then(|r| r.edit.as_mut()) {
                session.refusal = Some(message.clone());
            }
            self.status = message;
            return false;
        }
        let changed = self.store.document != document;
        self.store.document = document;
        self.store.revision = self.store.revision.saturating_add(1);
        if let Some(session) = self.merge.as_mut().and_then(|r| r.edit.as_mut()) {
            if changed {
                session.edited = true;
            }
            session.refusal = None;
        }
        true
    }

    /// AI merge for a box: an AI job works on the box's claim, and its result is delivered to the box as
    /// the "AI" choice by merge_finish_ai.
    pub(crate) fn merge_ai_hunk(&mut self, hunk: &str) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        if review.compare || review.edit.is_some() || review.stage != Stage::Reviewing {
            return;
        }
        if self.merge_box_working(hunk) {
            self.status = format!("The AI is already working on box {hunk}");
            return;
        }
        let Some(h) = review.hunk(hunk).cloned() else {
            return;
        };
        if h.is_non_spatial() {
            self.status = format!("Box {hunk} is a metadata/library conflict: pick Ours or Theirs");
            return;
        }
        if self.client.is_none() {
            self.error = Some("AI is offline. Check the MCP port and OpenCode installation.".into());
            return;
        }
        // The box's AI job takes the box's claim, which the review's own claim would block: the review
        // gives its claim up for as long as a box is worked on (reclaim_merge takes it again).
        self.release_merge_claim();
        let [x, y, w, height] = h.area;
        let area = Area::Region([x, y, x + w, y + height]);
        match self.queue_job(
            ai::Mode::Draw,
            ai_prompt(&h),
            area,
            String::new(),
            None,
            None,
        ) {
            Some(claim) => {
                if self.job_by_claim(claim).is_some_and(|j| j.working()) {
                    if let Some(review) = self.merge.as_mut() {
                        review.jobs.insert(claim, h.id.clone());
                        review.tags.remove(&h.id);
                    }
                    self.status = format!("AI merge is working on box {}", h.id);
                } else {
                    self.reclaim_merge();
                }
            }
            None => {
                if self.error.is_none() {
                    self.error = Some("The AI merge could not start".into());
                }
                self.reclaim_merge();
            }
        }
    }

    /// Whether an AI job's claim belongs to this review.
    pub(crate) fn merge_owns_claim(&self, claim: u64) -> bool {
        self.merge
            .as_ref()
            .is_some_and(|r| r.jobs.contains_key(&claim))
    }

    /// An AI merge job finished: its elements, checked against the box, become the box's "AI" choice.
    /// The job ends either way; a refused answer changes nothing.
    pub(crate) fn merge_finish_ai(&mut self, claim: u64, patch: Option<Patch>) {
        let now = std::time::Instant::now();
        let Some(review) = self.merge.as_mut() else {
            self.end_job(
                claim,
                JobState::Done {
                    at: now,
                    changed: false,
                },
            );
            return;
        };
        let Some(hunk_id) = review.jobs.remove(&claim) else {
            return;
        };
        let doc = review_document(review, &self.store.document);
        let outcome = match (patch, review.hunk(&hunk_id).cloned()) {
            (Some(patch), Some(hunk)) => check_ai_patch(&patch, &hunk, &doc, &review.result.doc)
                .map(|elements| (elements, one_line(&patch.summary))),
            (None, _) => Err(format!("The AI made no change to box {hunk_id}")),
            (_, None) => Err(format!("There is no box {hunk_id}")),
        };
        match outcome {
            Ok((elements, explanation)) => {
                match engine::resolve(&mut review.result, &hunk_id, Choice::Elements(elements)) {
                    Ok(()) => {
                        review.tags.insert(hunk_id.clone(), Tag::Ai(explanation));
                        self.status = format!("AI result for box {hunk_id}");
                        self.error = None;
                        self.refresh_merge_preview();
                        self.show_merge();
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            Err(message) => self.error = Some(message),
        }
        self.end_job(
            claim,
            JobState::Done {
                at: now,
                changed: false,
            },
        );
    }

    /// Stops the AI merge jobs of this review (Cancel and Apply end them).
    fn stop_merge_jobs(&mut self) {
        // The review gives its own claim up first, so stopping it does not cancel the review again, and
        // nothing is taken again while it closes.
        let claims: Vec<u64> = match self.merge.as_mut() {
            Some(r) => {
                let mut claims: Vec<u64> = r.jobs.keys().copied().collect();
                claims.extend(r.claim.take());
                r.jobs.clear();
                r.paused = false;
                claims
            }
            None => return,
        };
        for claim in claims {
            self.stop_job(claim);
        }
    }

    /// Cancel: the drawing is left exactly as it was.
    pub(crate) fn cancel_merge(&mut self) {
        if self.merge.as_ref().is_some_and(|r| r.edit.is_some()) {
            self.merge_cancel_edit();
        }
        if self.merge.is_none() {
            return;
        }
        self.stop_merge_jobs();
        if let Some(review) = self.merge.take() {
            self.store.document.viewport = review.viewport_before;
            self.preview = None;
            self.modal = Modal::None;
            self.status = "Merge cancelled · the drawing is unchanged".into();
        }
    }

    /// Apply merge: one commit from the drawing as it was. Refused while a conflict has no choice,
    /// unless `keep_ours` is set, which keeps ours for the rest. Compare only never applies.
    pub(crate) fn apply_merge(&mut self, keep_ours: bool) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        if review.compare {
            self.status = "Compare only: nothing is applied".into();
            return;
        }
        if review.stage != Stage::Reviewing {
            return;
        }
        if review.edit.is_some() {
            self.status = "Finish editing the box first: Done or Cancel".into();
            return;
        }
        if let Some(waiting) = self.merge_waiting() {
            self.status =
                format!("Waiting for {waiting} to finish: Apply merge is on once it runs");
            return;
        }
        let open = review.open();
        if open > 0 && !keep_ours {
            self.status = format!(
                "{open} conflict{} still need{} a choice",
                plural(open),
                if open == 1 { "s" } else { "" }
            );
            return;
        }
        self.stop_merge_jobs();
        let Some(review) = self.merge.take() else {
            return;
        };
        let mut finished = engine::finish(review.result.clone(), Side::Ours);
        apply_reverts(&mut finished, &self.store.document, &review.reverts);
        lineage::clear_pending(&mut finished);
        if let Err(message) =
            self.copy_merge_assets(&review.result, review.path.as_deref(), &review.pending_images)
        {
            self.merge = Some(review);
            self.error = Some(message);
            return;
        }
        let name = review.name.clone();
        let conflicts = review.conflicts();
        let applied_count = review
            .result
            .applied
            .len()
            .saturating_sub(review.reverts.len());
        let (queue, position) = (review.queue.clone(), review.position);
        self.preview = None;
        // The commit is made from the drawing's own view, so undo returns to it exactly; the applied
        // document keeps the view the review framed.
        let framed = std::mem::replace(
            &mut self.store.document.viewport,
            review.viewport_before.clone(),
        );
        finished.viewport = framed.clone();
        let committed = self.commit(finished);
        if committed {
            self.status = format!("Merged {name}");
            let detail = match (conflicts, applied_count) {
                (0, 0) => "No conflicts · merge applied.".into(),
                (0, a) => format!("No conflicts · {a} change{} applied.", plural(a)),
                (c, 0) => format!("{c} conflict{} resolved.", plural(c)),
                (c, a) => format!(
                    "{c} conflict{} resolved · {a} clean change{} applied.",
                    plural(c),
                    plural(a)
                ),
            };
            self.merge_notice = Some(MergeNotice {
                title: format!("Merged {name}"),
                detail,
                can_undo: self.store.can_undo(),
            });
            self.merge_next_in_queue(queue, position);
        } else {
            // The commit refused (a read-only window, say): the review stays as it was.
            self.store.document.viewport = framed;
            let doc = review_document(&review, &self.store.document);
            self.merge = Some(review);
            self.preview = Some(doc);
            if self.error.is_none() && !self.status.is_empty() {
                self.error = Some(self.status.clone());
            }
        }
    }

    /// Copies the pictures the merged drawing uses that this one lacks, each checked against its name.
    fn copy_merge_assets(
        &mut self,
        result: &MergeResult,
        path: Option<&Path>,
        pending_images: &[(String, Vec<u8>)],
    ) -> Result<(), String> {
        let mut folders = vec![assets::embedded_folder()];
        if let Some(path) = path {
            folders.insert(0, assets::folder_for(path));
        }
        for name in &result.assets_needed {
            if result.assets_copied.contains(name) || self.assets.load(name).is_ok() {
                continue;
            }
            let bytes = if let Some((_, raw)) = pending_images.iter().find(|(n, _)| n == name) {
                raw.clone()
            } else {
                assets::load_from(&folders, name)?
            };
            if !assets::matches_name(name, &bytes) {
                return Err(format!(
                    "The picture {name} does not match its name; the merge is not applied"
                ));
            }
            self.assets.add_bytes(&bytes)?;
        }
        Ok(())
    }

    /// Opening a drawing (by file, recent or drop) ends a review: nothing of it is kept.
    pub(crate) fn drop_merge_for_document_action(&mut self) {
        self.merge_notice = None;
        if self.merge.is_some() {
            self.cancel_merge();
        }
    }

    /// Lineage for a copy about to be written: the fork and the base the copy starts from. The drawing
    /// keeps its id; the original file never gets a base of its own.
    pub(crate) fn fork_for_copy(&mut self, how: ForkHow) -> Document {
        lineage::ensure_drawing_id(&mut self.store.document);
        let by = self.collab_display_name();
        let mut source = self.store.document.clone();
        let mut copy = lineage::fork(&mut source, how, &by, lineage::now_ms());
        // A copy saved from a live window starts from the room's last confirmed drawing, not from this
        // window's unconfirmed edits: that is the state a three-way merge back works against.
        if how == ForkHow::LiveCopy
            && let Some(room) = self.collab.confirmed_doc.clone()
            && let Some(lineage) = copy.meta.lineage.as_mut()
        {
            lineage.base = Some(lineage::manifest(&room));
            lineage.base_doc = lineage::snapshot(&room);
            if let Some(fork) = lineage.fork.as_mut() {
                fork.at = crate::merge::hash::document(&room);
            }
        }
        copy
    }

    /// Reads a drawing for a merge (File dialog, drop or the --merge flag).
    pub(crate) fn merge_file(&mut self, path: PathBuf, compare: bool) -> Result<(), String> {
        let (theirs, _) = persistence::load(&path)?;
        self.begin_merge(theirs, Some(path), compare, Stage::Choosing);
        if self.error.is_none() {
            Ok(())
        } else {
            Err(self
                .error
                .clone()
                .unwrap_or_else(|| "The merge did not start".into()))
        }
    }

    /// Merges or diffs against another open image tab in this window (including unsaved edits).
    pub(crate) fn merge_open_image(&mut self, index: usize, compare: bool) -> Result<(), String> {
        if index == self.active_image() {
            return Err(crate::app::merge_queue::MERGE_INTO_ITSELF.into());
        }
        if index >= self.image_count() {
            return Err("That drawing is no longer open.".into());
        }
        let (_, store, _) = self.image_data(index);
        let theirs = store.document.clone();
        let path = self.image_path(index).map(Path::to_path_buf);
        self.begin_merge(theirs, path, compare, Stage::Choosing);
        if self.error.is_none() {
            Ok(())
        } else {
            Err(self
                .error
                .clone()
                .unwrap_or_else(|| "The merge did not start".into()))
        }
    }

    /// Resumes a pending MCP merge stored in `meta.lineage.pending` when opening a drawing in the editor.
    pub(crate) fn resume_pending_merge(&mut self) {
        if self.merge.is_some() {
            return;
        }
        let Some(pending) = self
            .store
            .document
            .meta
            .lineage
            .as_ref()
            .and_then(|l| l.pending.clone())
        else {
            return;
        };
        let mut ours = self.store.document.clone();
        lineage::clear_pending(&mut ours);
        self.store.document = ours.clone();
        if hash::document(&ours) != pending.ours_hash {
            self.status = "A stale pending merge was cleared because the drawing changed".into();
            return;
        }
        let mut result = engine::merge_with(
            &ours,
            &pending.theirs,
            pending.base.as_deref(),
            Options {
                separate: pending.mode == "separate",
            },
        );
        for (id, value) in &pending.choices {
            let choice = match value {
                serde_json::Value::String(s) => match s.as_str() {
                    "ours" => Some(Choice::Ours),
                    "theirs" => Some(Choice::Theirs),
                    "both" => Some(Choice::Both),
                    _ => None,
                },
                serde_json::Value::Object(map) => map
                    .get("elements")
                    .and_then(|v| serde_json::from_value::<Vec<Element>>(v.clone()).ok())
                    .map(Choice::Elements),
                _ => None,
            };
            if let Some(c) = choice {
                let _ = engine::resolve(&mut result, id, c);
            }
        }
        let pending_images = pending
            .images
            .iter()
            .filter_map(|(name, b64)| {
                base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .ok()
                    .map(|bytes| (name.clone(), bytes))
            })
            .collect();
        let compare = pending.mode == "compare";
        let stage = if pending.choices.is_empty() && !compare {
            Stage::Choosing
        } else {
            Stage::Reviewing
        };
        let name = name_of(&pending.theirs, None);
        let default_filter = if result.hunks.is_empty() {
            Filter::All
        } else {
            Filter::Conflicts
        };
        let review = MergeReview {
            stage,
            compare,
            name,
            path: None,
            theirs: *pending.theirs,
            result,
            filter: default_filter,
            reverts: BTreeSet::new(),
            edit: None,
            compare_hunk: None,
            hover_preview: None,
            expanded_change: None,
            pending_images,
            tags: BTreeMap::new(),
            jobs: BTreeMap::new(),
            viewport_before: self.store.document.viewport.clone(),
            claim: None,
            reconnect: None,
            paused: false,
            queue: Vec::new(),
            position: None,
        };
        self.merge = Some(review);
        self.show_merge();
        self.frame_first_box();
        if stage == Stage::Reviewing && self.is_collab_active() {
            self.claim_merge();
        }
    }

    /// The drop card's Open: the dropped drawing opens in this window, as a recent drawing does.
    pub(crate) fn open_dropped_drawing(&mut self) {
        let Some(path) = self.drop_path.take() else {
            return;
        };
        self.modal = Modal::None;
        self.open_recent(path);
    }

    /// The drop card's Merge: the dropped drawing is merged into this one.
    pub(crate) fn merge_dropped_drawing(&mut self) {
        let Some(path) = self.drop_path.take() else {
            return;
        };
        self.modal = Modal::None;
        if let Err(e) = self.merge_file(path, false) {
            self.error = Some(e);
        }
    }

    pub(crate) fn cancel_dropped_drawing(&mut self) {
        self.drop_path = None;
        self.modal = Modal::None;
    }

    /// A drop of one drawing on the canvas asks what to do with it. Returns whether it did.
    pub(crate) fn ask_about_dropped_drawing(&mut self, files: &[PathBuf]) -> bool {
        let [path] = files else {
            return false;
        };
        let is_drawing = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(crate::app::files::EXTENSION));
        if !is_drawing || self.modal != Modal::None || self.merge.is_some() {
            return false;
        }
        self.drop_path = Some(path.clone());
        self.modal = Modal::DropChoice;
        true
    }

    /// The area one merge claims, as [left, top, right, bottom]: every box and every applied change, on
    /// both sides. None when the review changes nothing on the canvas.
    fn merge_claim_rect(&self) -> Option<[f32; 4]> {
        let review = self.merge.as_ref()?;
        let mut rects: Vec<[f32; 4]> = review.result.hunks.iter().map(|h| h.area).collect();
        for change in &review.result.applied {
            let found = match change.what {
                What::Added | What::Changed => review
                    .result
                    .doc
                    .elements
                    .iter()
                    .find(|e| e.id == change.id)
                    .map(|e| element_bounds(&review.result.doc, e)),
                What::Deleted => self
                    .store
                    .document
                    .elements
                    .iter()
                    .find(|e| e.id == change.id)
                    .map(|e| element_bounds(&self.store.document, e)),
            };
            if let Some([x, y, w, h]) = found {
                rects.push([x, y, w.max(12.0), h.max(12.0)]);
            }
        }
        if rects.is_empty() {
            return None;
        }
        let left = rects.iter().map(|r| r[0]).fold(f32::MAX, f32::min);
        let top = rects.iter().map(|r| r[1]).fold(f32::MAX, f32::min);
        let right = rects.iter().map(|r| r[0] + r[2]).fold(f32::MIN, f32::max);
        let bottom = rects.iter().map(|r| r[1] + r[3]).fold(f32::MIN, f32::max);
        Some([left, top, right, bottom])
    }

    /// In a live Share room, takes a room claim over the merge area so peers see who is merging.
    /// Local single-user merges do not create a job or timer.
    fn claim_merge(&mut self) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        if review.compare || review.claim.is_some() || !self.is_collab_active() {
            return;
        }
        let Some(rect) = self.merge_claim_rect() else {
            return;
        };
        let name = review.name.clone();
        match self.queue_merge_claim(&name, Area::Region(rect)) {
            Some(claim) => {
                if let Some(review) = self.merge.as_mut() {
                    review.claim = Some(claim);
                }
            }
            // The window refused the claim (its message is the error): the review does not stand without it.
            None => self.cancel_merge(),
        }
    }

    /// The label of the claim this review waits for, while an overlapping AI job or workspace lease is running.
    /// Apply waits on it; None once the area is clear.
    pub(crate) fn merge_waiting(&self) -> Option<String> {
        let review = self.merge.as_ref()?;
        if let Some(claim) = review.claim {
            let job = self.job_by_claim(claim)?;
            if job.state != JobState::Queued {
                return None;
            }
            let rect = job.area.rect()?;
            let blocking = self
                .claims
                .iter()
                .find(|c| {
                    c.id != claim
                        && c.state == ClaimState::Running
                        && c.area.rect().is_none_or(|theirs| touches(theirs, rect))
                })
                .map(|c| c.label.clone());
            return Some(blocking.unwrap_or_else(|| "another job".into()));
        }
        let rect = self.merge_claim_rect()?;
        self.claims
            .iter()
            .find(|c| {
                !review.jobs.contains_key(&c.id)
                    && c.state == ClaimState::Running
                    && c.area.rect().is_none_or(|theirs| touches(theirs, rect))
            })
            .map(|c| c.label.clone())
    }

    /// The room refused this review's claim (the view turned read-only, say): the review ends, and the
    /// refusal stays as the error.
    pub(super) fn merge_claim_refused(&mut self, claim: u64) {
        if self.merge.as_ref().is_some_and(|r| r.claim == Some(claim)) {
            let message = self.error.clone();
            self.cancel_merge();
            self.error = message;
        }
    }

    /// The live session ended under an open review (stopped, kicked, link ended): its claim went with the
    /// room, so the review is cancelled and the drawing is left as the room last had it.
    pub(super) fn end_merge_with_session(&mut self) {
        if self.merge.as_ref().is_some_and(|r| r.claim.is_some()) {
            self.cancel_merge();
        }
    }

    /// Cancel on the review. A reconnect's review asks first when it would drop unconfirmed edits.
    pub(crate) fn request_cancel_merge(&mut self) {
        let unconfirmed = self
            .merge
            .as_ref()
            .filter(|r| r.edit.is_none())
            .and_then(|r| r.reconnect)
            .unwrap_or(0);
        if unconfirmed > 0 {
            self.modal = Modal::DiscardEdits;
        } else {
            self.cancel_merge();
        }
    }

    /// "Keep reviewing": the confirm closes and the review goes on.
    pub(crate) fn keep_reviewing(&mut self) {
        self.modal = Modal::None;
    }

    /// "Discard N changes": the unconfirmed edits go, and the review ends with the room's drawing.
    pub(crate) fn discard_reconnect_edits(&mut self) {
        let unconfirmed = self.merge.as_ref().and_then(|r| r.reconnect).unwrap_or(0);
        self.modal = Modal::None;
        self.cancel_merge();
        self.status = format!(
            "Discarded {unconfirmed} unconfirmed change{}",
            plural(unconfirmed)
        );
    }

    /// A reconnecting guest's review: the room's drawing is ours, the guest's drawing (with its unconfirmed
    /// edits) is theirs, and the last confirmed drawing is the base. The unconfirmed edits are no longer
    /// pending; Apply sends the one result, Cancel drops them. False (the review did not start) leaves the
    /// window as it was, so the caller resends.
    pub(super) fn open_reconnect_review(
        &mut self,
        base: Document,
        theirs: Document,
        unconfirmed: usize,
    ) -> bool {
        let Some(room) = self.collab.confirmed_doc.clone() else {
            return false;
        };
        let prior = self.store.document.clone();
        let prior_pending = std::mem::take(&mut self.collab.pending_ops);
        let mut ours = room;
        ours.viewport = prior.viewport.clone();
        self.commit_without_save(ours);
        self.begin_merge_as(
            theirs,
            None,
            false,
            Stage::Reviewing,
            Some(RECONNECT_TITLE),
            Some(base),
        );
        match self.merge.as_mut() {
            Some(review) => {
                review.reconnect = Some(unconfirmed);
                true
            }
            None => {
                self.commit_without_save(prior);
                self.collab.pending_ops = prior_pending;
                false
            }
        }
    }

    /// File → Live connections → Merge a copy…: the link's drawing opens in this window (as its owner, for
    /// a persistent link), then the file chooser asks which copy to merge into it.
    pub(crate) fn merge_a_copy_into_link(&mut self, tx: &mut Tx, drawing: PathBuf) {
        self.modal = Modal::None;
        if !drawing.exists() {
            self.error = Some(format!("The drawing is missing: {}", drawing.display()));
            return;
        }
        if self.file.as_ref() != Some(&drawing) {
            let action = match self.read_for_open(&drawing) {
                Ok(action) => action,
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            };
            self.request_document_action(action);
            if self.file.as_ref() != Some(&drawing) {
                // The window asked something first (unsaved changes): the drawing is not open yet.
                return;
            }
        }
        self.merge_drawing(tx, false);
    }

    /// An AI merge job is about to take a box: the review's claim is released, and stays released while
    /// a box is with an AI job.
    fn release_merge_claim(&mut self) {
        let Some(claim) = self.merge.as_mut().and_then(|r| r.claim.take()) else {
            return;
        };
        if let Some(review) = self.merge.as_mut() {
            review.paused = true;
        }
        self.stop_job(claim);
    }

    /// Once no box is with an AI job any more, the review holds its area again, as it did when it opened.
    /// The claim queues if another job still overlaps it.
    pub(super) fn reclaim_merge(&mut self) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        if !review.paused
            || review.claim.is_some()
            || review.compare
            || review.stage != Stage::Reviewing
            || review.edit.is_some()
        {
            return;
        }
        let boxes_working = review
            .jobs
            .keys()
            .any(|claim| self.job_by_claim(*claim).is_some_and(|j| j.working()));
        if boxes_working {
            return;
        }
        if let Some(review) = self.merge.as_mut() {
            review.paused = false;
        }
        self.claim_merge();
    }

    /// Snapshot aid (the --merge-show flag): shows one of the review's states on the first box.
    pub(crate) fn merge_show(&mut self, what: &str) {
        let Some(first) = self
            .merge
            .as_ref()
            .and_then(|r| r.result.hunks.first().map(|h| h.id.clone()))
        else {
            return;
        };
        match what {
            "compare" => self.merge_toggle_compare(&first),
            // A reconnect's review, as a reconnecting guest sees it (its title and Cancel's confirm).
            "reconnect" => {
                if let Some(review) = self.merge.as_mut() {
                    review.name = RECONNECT_TITLE.to_owned();
                    review.reconnect = Some(1);
                }
                self.show_merge();
            }
            "edit" => self.merge_begin_edit(&first),
            "ai" => {
                // The result an AI merge job would deliver: theirs for the box, explained.
                let elements = self
                    .merge
                    .as_ref()
                    .and_then(|r| r.hunk(&first).cloned().map(|h| (r, h)))
                    .map(|(r, h)| {
                        r.result
                            .doc
                            .elements
                            .iter()
                            .filter(|e| h.ids.contains(&e.id))
                            .cloned()
                            .collect::<Vec<Element>>()
                    })
                    .unwrap_or_default();
                if let Some(review) = self.merge.as_mut() {
                    let _ = engine::resolve(&mut review.result, &first, Choice::Elements(elements));
                    review.tags.insert(
                        first.clone(),
                        Tag::Ai("Kept theirs' move and ours' colour".into()),
                    );
                }
                self.refresh_merge_preview();
                self.show_merge();
            }
            _ => {}
        }
    }
}
