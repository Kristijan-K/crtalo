//! Merging another drawing into the open one: the analysis card, the review on the canvas, and Apply or
//! Cancel. The engine is src/merge; this file keeps the window's review state. The Store is never
//! changed during a review: the merged result is shown as the preview, Cancel drops it, and Apply makes
//! one commit (one undo step) from the untouched drawing.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::{AppState, Modal};
use crate::assets;
use crate::merge::engine::{self, Choice, Hunk, HunkKind, MergeResult, Options, Side};
use crate::merge::lineage;
use crate::persistence;
use crate::scene::{Document, Element, Viewport};
use rune::TextEdit;

/// The analysis card (before anything is shown on the canvas), or the review itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Analysis,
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
    /// The hunk being edited by hand (its elements are the window's `merge_text`).
    pub editing: Option<String>,
    /// The hunk whose three versions the panel shows.
    pub compare_hunk: Option<String>,
    /// Hunks whose current choice came from AI merge, with its one-line explanation.
    pub ai: BTreeMap<String, String>,
    /// The drawing's view when the merge began: Cancel restores it, and Apply's undo step starts from it.
    pub viewport_before: Viewport,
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

    pub fn hunk(&self, id: &str) -> Option<&Hunk> {
        self.result.hunks.iter().find(|h| h.id == id)
    }
}

/// The base both drawings started from, when theirs (or ours) is a copy of the other and carries the
/// state it was copied from. None: the merge goes two-way.
pub fn merge_base(ours: &Document, theirs: &Document) -> Option<Document> {
    let ours_id = id_of(ours);
    let theirs_id = id_of(theirs);
    if let Some(from) = fork_from(theirs)
        && from == ours_id
        && let Some(base) = theirs
            .meta
            .lineage
            .as_ref()
            .and_then(lineage::base_snapshot)
    {
        return Some(base);
    }
    if let Some(from) = fork_from(ours)
        && from == theirs_id
        && let Some(base) = ours.meta.lineage.as_ref().and_then(lineage::base_snapshot)
    {
        return Some(base);
    }
    None
}

fn id_of(doc: &Document) -> String {
    doc.meta
        .lineage
        .as_ref()
        .map(|l| l.drawing_id.clone())
        .unwrap_or_default()
}

fn fork_from(doc: &Document) -> Option<String> {
    doc.meta
        .lineage
        .as_ref()
        .and_then(|l| l.fork.as_ref())
        .map(|f| f.from.clone())
        .filter(|f| !f.is_empty())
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
    let then = fork.unix_ms;
    Some(format!(
        "{by}'s copy from {}",
        crate::app::files::ago(then / 1000, now / 1000)
    ))
}

/// The line above Review: what kind of merge it is and what it will do.
pub fn analysis_line(review: &MergeReview) -> String {
    let applied = review.result.applied.len();
    let conflicts = review.conflicts();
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
            format!(
                "{head} · {applied} change{} apply cleanly · {conflicts} conflict{}",
                plural(applied),
                plural(conflicts)
            )
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// The document the review shows: the engine's result with the person's "Keep ours" reverts applied.
pub fn review_document(review: &MergeReview, ours: &Document) -> Document {
    let mut doc = review.result.doc.clone();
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
/// answer must look like. The answer is read by parse_ai_reply, which refuses anything outside the box.
pub fn ai_prompt(hunk: &Hunk) -> String {
    let side = |pick: fn(&crate::merge::engine::Sides) -> &Option<Element>| {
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
keep both sides' intent: positions from whoever moved them, text from whoever wrote it. Return JSON only: \
{{\"elements\":[...complete merged elements...],\"explanation\":\"one line\"}}. Every element must lie \
inside \"box\" [x, y, w, h]; anything outside is refused.\n{payload}"
    )
}

/// Reads an AI merge answer for a hunk: its elements, which must all lie inside the hunk's box, and the
/// one-line explanation.
#[allow(dead_code)] // The AI job hands its answer here; the job itself is not wired yet.
pub fn parse_ai_reply(
    text: &str,
    hunk: &Hunk,
    doc: &Document,
) -> Result<(Vec<Element>, String), String> {
    let value: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|e| format!("The AI answer is not JSON: {e}"))?;
    let elements: Vec<Element> = serde_json::from_value(
        value
            .get("elements")
            .cloned()
            .ok_or("The AI answer has no elements")?,
    )
    .map_err(|e| format!("The AI elements are not drawing elements: {e}"))?;
    let [bx, by, bw, bh] = hunk.area;
    for e in &elements {
        let [x, y, w, h] = crate::canvas_api::geometry::element_bounds(doc, e);
        let inside =
            x >= bx - 0.5 && y >= by - 0.5 && x + w <= bx + bw + 0.5 && y + h <= by + bh + 0.5;
        if !inside {
            return Err(format!(
                "The AI changed {} outside its box; the answer is refused",
                e.id
            ));
        }
    }
    let explanation = value
        .get("explanation")
        .and_then(|v| v.as_str())
        .unwrap_or("AI merge")
        .to_string();
    Ok((elements, explanation))
}

impl AppState {
    /// Starts a merge of a drawing read from `path`. The analysis card is shown first, unless the
    /// window opens straight into the review (the --merge flag).
    pub(crate) fn begin_merge(
        &mut self,
        theirs: Document,
        path: Option<PathBuf>,
        compare: bool,
        stage: Stage,
    ) {
        if self.merge.is_some() {
            self.error = Some("Finish the merge in progress first: Apply merge or Cancel".into());
            return;
        }
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            self.error = Some(message);
            return;
        }
        let ours = self.store.document.clone();
        let base = merge_base(&ours, &theirs);
        let result = engine::merge_with(&ours, &theirs, base.as_ref(), Options::default());
        let review = MergeReview {
            stage,
            compare,
            name: name_of(&theirs, path.as_deref()),
            path,
            theirs,
            result,
            filter: Filter::All,
            reverts: BTreeSet::new(),
            editing: None,
            compare_hunk: None,
            ai: BTreeMap::new(),
            viewport_before: self.store.document.viewport.clone(),
        };
        self.merge = Some(review);
        self.error = None;
        match stage {
            Stage::Analysis => {
                self.modal = Modal::MergeStart;
                self.status = "Review the merge before anything changes".into();
            }
            Stage::Reviewing => {
                self.show_merge();
                self.frame_first_box();
            }
        }
    }

    /// Opens the review at once (the analysis card is skipped).
    pub(crate) fn review_merge(&mut self) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        review.stage = Stage::Reviewing;
        self.modal = Modal::None;
        self.show_merge();
        self.frame_first_box();
    }

    /// Brings the review's first box into view (the rows frame the others when pressed).
    fn frame_first_box(&mut self) {
        let first = self
            .merge
            .as_ref()
            .and_then(|r| r.result.hunks.first().map(|h| h.id.clone()));
        if let Some(id) = first {
            self.merge_frame_hunk(&id);
        }
    }

    /// Brings a box into view (the Merge panel's rows do this when pressed).
    pub(crate) fn merge_frame_hunk(&mut self, hunk: &str) {
        let Some([x, y, w, h]) = self
            .merge
            .as_ref()
            .and_then(|r| r.hunk(hunk))
            .map(|h| h.area)
        else {
            return;
        };
        self.focus_world_rect([x, y, x + w, y + h]);
        // The canvas draws the preview, so the view it shows is the store's view copied onto it.
        self.sync_preview_view();
    }

    /// The preview keeps the drawing's view (pan and zoom) so the review shows where the store is.
    fn sync_preview_view(&mut self) {
        let viewport = self.store.document.viewport.clone();
        if let Some(preview) = self.preview.as_mut() {
            preview.viewport = viewport;
        }
    }

    /// Re-runs the analysis as separate content: theirs is placed beside ours, whatever the lineage.
    pub(crate) fn merge_as_separate(&mut self) {
        let Some(review) = self.merge.take() else {
            return;
        };
        let ours = self.store.document.clone();
        let result = engine::merge_with(&ours, &review.theirs, None, Options { separate: true });
        self.merge = Some(MergeReview { result, ..review });
        self.review_merge();
    }

    /// Shows the review's document on the canvas and the status of its open conflicts.
    pub(crate) fn show_merge(&mut self) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        let mut doc = review_document(review, &self.store.document);
        doc.viewport = self.store.document.viewport.clone();
        let open = review.open();
        self.preview = Some(doc);
        self.status = if review.compare {
            format!("Comparing with {} · nothing can be applied", review.name)
        } else if open > 0 {
            format!(
                "Merging {} · {open} conflict{} to choose",
                review.name,
                plural(open)
            )
        } else {
            format!("Merging {} · ready to apply", review.name)
        };
    }

    fn refresh_merge_preview(&mut self) {
        let doc = self
            .merge
            .as_ref()
            .map(|r| review_document(r, &self.store.document));
        if doc.is_some() {
            self.preview = doc;
        }
    }

    /// Ours, theirs or both for one hunk (`side`: "ours", "theirs" or "both").
    pub(crate) fn merge_choose(&mut self, hunk: &str, side: &str) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        if review.compare {
            return;
        }
        let choice = match side {
            "ours" => Choice::Ours,
            "theirs" => Choice::Theirs,
            _ => Choice::Both,
        };
        review.ai.remove(hunk);
        if let Err(e) = engine::resolve(&mut review.result, hunk, choice) {
            self.error = Some(e);
            return;
        }
        self.refresh_merge_preview();
        self.show_merge();
    }

    /// Chooses ours or theirs for every conflict hunk that has no choice yet (or all of them).
    pub(crate) fn merge_take_all(&mut self, side: &str) {
        let ids: Vec<String> = match self.merge.as_ref() {
            Some(r) if !r.compare => r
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

    /// Shows the three versions of a hunk (base, ours, theirs), or hides them when already shown.
    pub(crate) fn merge_toggle_compare(&mut self, hunk: &str) {
        if let Some(review) = self.merge.as_mut() {
            review.compare_hunk = if review.compare_hunk.as_deref() == Some(hunk) {
                None
            } else {
                Some(hunk.to_string())
            };
        }
    }

    /// Edit: the hunk's elements as JSON in a text box. Done takes them as the hunk's choice.
    pub(crate) fn merge_begin_edit(&mut self, hunk: &str) {
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        let Some(h) = review.result.hunks.iter().find(|h| h.id == hunk) else {
            return;
        };
        let current = review_document(review, &self.store.document);
        let elements: Vec<Element> = current
            .elements
            .iter()
            .filter(|e| h.ids.contains(&e.id))
            .cloned()
            .collect();
        let json = serde_json::to_string_pretty(&elements).unwrap_or_else(|_| "[]".into());
        review.editing = Some(hunk.to_string());
        self.merge_text = TextEdit::new(json);
        self.status = "Edit the elements in this box, then Done editing".into();
    }

    /// Done editing: the JSON becomes the hunk's choice, if every element lies inside the box.
    pub(crate) fn merge_finish_edit(&mut self) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        let Some(hunk) = review.editing.clone() else {
            return;
        };
        let elements: Vec<Element> = match serde_json::from_str(&self.merge_text.text) {
            Ok(elements) => elements,
            Err(e) => {
                self.error = Some(format!("The elements are not valid: {e}"));
                return;
            }
        };
        let Some(h) = review.hunk(&hunk).cloned() else {
            return;
        };
        let [bx, by, bw, bh] = h.area;
        let doc = review.result.doc.clone();
        for e in &elements {
            let [x, y, w, ht] = crate::canvas_api::geometry::element_bounds(&doc, e);
            if x < bx - 0.5 || y < by - 0.5 || x + w > bx + bw + 0.5 || y + ht > by + bh + 0.5 {
                self.error = Some(format!("{} lies outside its box", e.id));
                return;
            }
        }
        let Some(review) = self.merge.as_mut() else {
            return;
        };
        review.editing = None;
        review.ai.remove(&hunk);
        if let Err(e) = engine::resolve(&mut review.result, &hunk, Choice::Elements(elements)) {
            self.error = Some(e);
            return;
        }
        self.refresh_merge_preview();
        self.show_merge();
    }

    /// Takes an AI merge answer for a hunk as its choice. The answer is refused when it leaves the box.
    #[allow(dead_code)] // Called when the AI job's answer arrives (not wired yet).
    pub(crate) fn merge_accept_ai(&mut self, hunk: &str, reply: &str) -> Result<(), String> {
        let Some(review) = self.merge.as_mut() else {
            return Err("No merge is open".into());
        };
        let h = review
            .hunk(hunk)
            .cloned()
            .ok_or_else(|| format!("There is no box {hunk}"))?;
        let doc = review.result.doc.clone();
        let (elements, explanation) = parse_ai_reply(reply, &h, &doc)?;
        engine::resolve(&mut review.result, hunk, Choice::Elements(elements))?;
        review.ai.insert(hunk.to_string(), explanation);
        self.refresh_merge_preview();
        self.show_merge();
        Ok(())
    }

    /// Cancel: the drawing is left exactly as it was.
    pub(crate) fn cancel_merge(&mut self) {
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
        let open = review.open();
        if open > 0 && !keep_ours {
            self.status = format!(
                "{open} conflict{} still need{} a choice",
                plural(open),
                if open == 1 { "s" } else { "" }
            );
            return;
        }
        let review = self.merge.take().expect("checked above");
        let mut finished = engine::finish(review.result.clone(), Side::Ours);
        apply_reverts(&mut finished, &self.store.document, &review.reverts);
        if let Err(message) = self.copy_merge_assets(&review.result, review.path.as_deref()) {
            self.merge = Some(review);
            self.error = Some(message);
            return;
        }
        let name = review.name.clone();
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
        } else {
            // The commit refused (a read-only window, say): the review stays as it was.
            self.store.document.viewport = framed;
            let doc = review_document(&review, &self.store.document);
            self.merge = Some(review);
            self.preview = Some(doc);
        }
    }

    /// Copies the pictures the merged drawing uses that this one lacks, each checked against its name.
    fn copy_merge_assets(
        &mut self,
        result: &MergeResult,
        path: Option<&Path>,
    ) -> Result<(), String> {
        let mut folders = vec![assets::embedded_folder()];
        if let Some(path) = path {
            folders.insert(0, assets::folder_for(path));
        }
        for name in &result.assets_needed {
            if result.assets_copied.contains(name) || self.assets.load(name).is_ok() {
                continue;
            }
            let bytes = assets::load_from(&folders, name)?;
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
        if self.merge.take().is_some() {
            self.preview = None;
        }
    }

    /// Lineage for a copy about to be written: the fork and the base the copy starts from. The drawing
    /// keeps its id; the original file never gets a base of its own.
    pub(crate) fn fork_for_copy(&mut self, how: lineage::ForkHow) -> Document {
        lineage::ensure_drawing_id(&mut self.store.document);
        let by = self.collab_display_name();
        let mut source = self.store.document.clone();
        lineage::fork(&mut source, how, &by, lineage::now_ms())
    }

    /// Reads a drawing for a merge (File dialog, drop or the --merge flag).
    pub(crate) fn merge_file(&mut self, path: PathBuf, compare: bool) -> Result<(), String> {
        let (theirs, _) = persistence::load(&path)?;
        self.begin_merge(theirs, Some(path), compare, Stage::Analysis);
        if self.merge.is_some() {
            Ok(())
        } else {
            Err(self
                .error
                .clone()
                .unwrap_or_else(|| "The merge did not start".into()))
        }
    }
}

impl AppState {
    /// The AI merge button. The job is not started yet: until it is, the box is chosen by hand.
    pub(crate) fn merge_ai_hunk(&mut self, hunk: &str) {
        let Some(review) = self.merge.as_ref() else {
            return;
        };
        let Some(h) = review.hunk(hunk).cloned() else {
            return;
        };
        // The prompt is what the job will send; the answer goes through merge_accept_ai.
        let _prompt = ai_prompt(&h);
        self.error = Some(format!(
            "AI merge for box {hunk} is not connected yet: choose Ours, Theirs, Both or Edit"
        ));
    }

    pub(crate) fn merge_cancel_edit(&mut self) {
        if let Some(review) = self.merge.as_mut() {
            review.editing = None;
            self.status = "Edit cancelled".into();
        }
        self.show_merge();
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
}
