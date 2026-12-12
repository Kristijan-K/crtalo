//! The quality inspector panel's window state and actions.
//!
//! People's counterpart to the headless inspect tool: the same deterministic
//! engine (crate::canvas_api::inspect) over the live document. Scanning happens
//! only when the panel opens, when Refresh is pressed, or to revalidate a fix
//! before it is applied -- never while drawing a frame. Severity and category
//! filters are applied to the cached report, so paging through a capped report
//! (2,000 findings over at most 5,000 elements) never rescans either.
//!
//! Applying a fix is deliberately two presses. The first builds the proposed
//! fix on a clone, verifies on the clone that it clears the finding, moves
//! what is actually drawn and introduces no new blocking finding, and holds
//! that clone as a non-destructive preview (the changed elements are selected
//! and focused, and the exact before/after bounds are recorded in
//! [`FixPreview`]). The second press revalidates everything against the
//! current drawing and commits as one undo step. If safety cannot be
//! established, no confirm is offered: the refusal reason is kept per finding
//! as advice instead. Cancel, closing the panel or a stale finding discards
//! the preview. Committing goes through AppState::commit, so every guard the
//! editor already has (locks, claims, read-only) still applies.

use super::{AppState, Modal};
use crate::canvas_api::geometry::element_bounds;
use crate::canvas_api::inspect::{
    Finding, InspectOptions, InspectTarget, Report, Severity, inspect_document_for_target,
};
use crate::export::spec::{Crop, PAGE as EXPORT_PAGE};
use crate::scene::{Document, Element};
use std::collections::{HashMap, HashSet};

/// The part of the drawing an inspection covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectScope {
    #[default]
    Full,
    Selection,
    Region,
}

impl InspectScope {
    pub fn label(self) -> &'static str {
        match self {
            InspectScope::Full => "Full drawing",
            InspectScope::Selection => "Selection",
            InspectScope::Region => "Region",
        }
    }
}

/// The export size the detail checks (text too small to read, hairline strokes)
/// are judged at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectExport {
    /// The Export dialog's own width and height.
    #[default]
    Dialog,
    /// The engine default: 1,600 px on the page's long side.
    Default,
    /// A large still: 3,200 px wide.
    Large,
}

impl InspectExport {
    pub fn label(self) -> &'static str {
        match self {
            InspectExport::Dialog => "Dialog size",
            InspectExport::Default => "1,600 px",
            InspectExport::Large => "3,200 px",
        }
    }
}

/// Findings shown at once; the rest wait behind "Show more".
const PAGE_FINDINGS: usize = 50;

/// Which finding a row selection refers to, stable across a rescan.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FindingKey {
    code: String,
    ids: Vec<String>,
    at: Option<[u32; 2]>,
}

fn key_of(finding: &Finding) -> FindingKey {
    FindingKey {
        code: finding.code.clone(),
        ids: finding.ids.clone(),
        at: finding.at.map(|[x, y]| [x.to_bits(), y.to_bits()]),
    }
}

/// One touched element's actual geometry change in a fix preview, as world
/// rectangles [x, y, w, h] before and after the proposed fix.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewChange {
    pub id: String,
    pub before: [f32; 4],
    pub after: [f32; 4],
}

/// A deterministic fix built and verified on a clone, held as a
/// non-destructive preview until confirmed or discarded. This is the
/// preview-state interface later work (scoped AI repair) builds on: the
/// finding identity, the revision and target it was verified against, every
/// touched element with its before/after geometry, and the full proposed
/// document. Nothing here has touched the live drawing.
#[derive(Clone, Debug)]
pub struct FixPreview {
    /// The finding code this preview repairs.
    pub code: String,
    /// The finding's element ids, in report order.
    pub ids: Vec<String>,
    /// The drawing revision the proposal was built and verified against.
    /// Confirming at any other revision discards the preview as stale.
    pub revision: u64,
    /// The inspection target the proposal was verified under.
    pub target: InspectTarget,
    /// Every element the fix touches, including carried children.
    pub touched: Vec<String>,
    /// A one-line account of the change, for the panel.
    pub summary: String,
    /// The actual geometry change per touched element.
    pub changes: Vec<PreviewChange>,
    /// The full proposed document (a clone; the live drawing is unchanged).
    pub document: Document,
}

/// The inspector panel: open or closed, what to scan, the last report and the
/// finding being previewed. Window state only: never saved and never undone.
#[derive(Clone, Debug)]
pub struct InspectState {
    pub open: bool,
    pub scope: InspectScope,
    pub export: InspectExport,
    /// Keep only findings at or above this severity; None keeps everything.
    pub min_severity: Option<Severity>,
    /// Keep only findings in this category; None keeps every category.
    pub category: Option<&'static str>,
    /// The last scan, with the settings it was scanned under.
    pub report: Option<Report>,
    scanned_revision: Option<u64>,
    scanned_scope: InspectScope,
    scanned_export: InspectExport,
    scanned_selection: Vec<String>,
    scanned_region: Option<[f32; 4]>,
    /// The staleness key beyond scope: target, theme, paper and the resolved
    /// export size the cached report was scanned under. Changing any of them
    /// makes the report stale instead of silently judging by old settings.
    scanned_target: Option<InspectTarget>,
    scanned_dark: bool,
    scanned_paper: Option<String>,
    scanned_export_size: (Option<u32>, Option<u32>),
    /// The finding whose elements are selected as a preview.
    selected: Option<FindingKey>,
    /// The finding armed for a confirming second press.
    armed: Option<FindingKey>,
    /// The verified proposed fix held for confirmation, if any. Discarded on
    /// cancel, on closing the panel, on a new scan and on any stale finding.
    preview: Option<FixPreview>,
    /// Why a concrete fix was refused (unsafe, a no-op, or unverifiable),
    /// per finding, so the row shows advice instead of a confirm action.
    fix_refusals: HashMap<FindingKey, String>,
    /// How many filtered findings the list shows.
    shown: usize,
    /// What the panel last did, in words a person can act on.
    pub message: String,
}

impl Default for InspectState {
    fn default() -> Self {
        Self {
            open: false,
            scope: InspectScope::Full,
            export: InspectExport::Dialog,
            min_severity: None,
            category: None,
            report: None,
            scanned_revision: None,
            scanned_scope: InspectScope::Full,
            scanned_export: InspectExport::Dialog,
            scanned_selection: Vec::new(),
            scanned_region: None,
            scanned_target: None,
            scanned_dark: false,
            scanned_paper: None,
            scanned_export_size: (None, None),
            selected: None,
            armed: None,
            preview: None,
            fix_refusals: HashMap::new(),
            shown: PAGE_FINDINGS,
            message: String::new(),
        }
    }
}

/// The category a finding code belongs to, for grouping and filtering.
pub fn category_of(code: &str) -> &'static str {
    match code {
        "text_clipped" | "text_awkward_wrap" => "Text",
        "shapes_overlap" | "label_overlap" | "shape_hidden" => "Overlap",
        "connector_crossing" | "connector_crosses_shape" => "Connectors",
        "spacing_tight" | "spacing_uneven" => "Spacing",
        "low_contrast" => "Contrast",
        "off_canvas" | "blank_result" => "Page",
        "scene_empty" | "scene_unassigned" | "scene_clip" => "Scenes",
        "broken_binding" | "orphan_parent" => "Bindings",
        "excessive_detail" => "Export detail",
        _ => "Other",
    }
}

/// Every category, in the order the filter cycles through them.
const CATEGORIES: &[&str] = &[
    "Text",
    "Overlap",
    "Connectors",
    "Spacing",
    "Contrast",
    "Page",
    "Scenes",
    "Bindings",
    "Export detail",
    "Other",
];

fn round2(n: f32) -> f32 {
    (n * 100.0).round() / 100.0
}

/// The export pixel size a judge setting means, as (width, height) options.
fn export_size(judge: InspectExport, state: &AppState) -> (Option<f32>, Option<f32>) {
    match judge {
        InspectExport::Default => (None, None),
        InspectExport::Large => (Some(3200.0), None),
        InspectExport::Dialog => {
            let parse = |text: &str, fallback: f32| {
                text.trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite() && *n >= 16.0)
                    .unwrap_or(fallback)
            };
            (
                Some(parse(&state.export.width.text, 1280.0)),
                Some(parse(&state.export.height.text, 800.0)),
            )
        }
    }
}

impl AppState {
    /// Open or close the inspector. Opening scans when there is no report yet or
    /// the drawing changed since the last scan; closing discards any fix
    /// preview, so reopening never confirms a stale proposal.
    pub fn toggle_inspect_panel(&mut self) {
        self.inspect.open = !self.inspect.open;
        if self.inspect.open && self.inspect_stale() {
            self.run_inspect();
        } else if !self.inspect.open {
            self.inspect.preview = None;
            self.inspect.armed = None;
        }
    }

    /// Close the inspector, returning whether it was open (for Escape).
    /// Closing discards any fix preview.
    pub fn close_inspect_panel(&mut self) -> bool {
        if self.inspect.open {
            self.inspect.open = false;
            self.inspect.preview = None;
            self.inspect.armed = None;
            true
        } else {
            false
        }
    }

    /// What an editor inspection is measured against. An explicit Page
    /// export crop checks that real crop (`export::spec::PAGE`, named with
    /// its dimensions in the report); a drawing with scenes is judged per
    /// scene, as a slide export shows it; anything else is the drawing
    /// itself, with no assumed finite page. A selection or region scope
    /// filters findings but never becomes the page boundary.
    pub fn editor_inspect_target(&self) -> InspectTarget {
        if self.export.crop == Crop::Page {
            InspectTarget::Page(EXPORT_PAGE)
        } else if crate::scenes::scenes(&self.store.document).is_empty() {
            InspectTarget::Drawing
        } else {
            InspectTarget::Scenes
        }
    }

    /// The resolved export pixel size a judge setting means, as comparable
    /// bits for the staleness key.
    fn export_size_bits(&self, export: InspectExport) -> (Option<u32>, Option<u32>) {
        let (w, h) = export_size(export, self);
        (w.map(|n| n.to_bits()), h.map(|n| n.to_bits()))
    }

    /// Whether the cached report no longer describes the drawing or the settings.
    pub fn inspect_stale(&self) -> bool {
        let panel = &self.inspect;
        if panel.report.is_none() {
            return true;
        }
        if panel.scanned_revision != Some(self.store.revision)
            || panel.scanned_scope != panel.scope
            || panel.scanned_export != panel.export
            || panel.scanned_target != Some(self.editor_inspect_target())
            || panel.scanned_dark != self.dark.get()
            || panel.scanned_paper != self.store.document.meta.paper
            || panel.scanned_export_size != self.export_size_bits(panel.export)
        {
            return true;
        }
        match panel.scope {
            InspectScope::Selection => panel.scanned_selection != self.selected,
            InspectScope::Region => {
                panel.scanned_region
                    != self
                        .region_world()
                        .map(|r| [r[0], r[1], r[2] - r[0], r[3] - r[1]])
            }
            InspectScope::Full => false,
        }
    }

    /// The options one scan runs under, for a scope snapshot.
    fn scan_options(
        &self,
        scope: InspectScope,
        export: InspectExport,
        selection: &[String],
        region: Option<[f32; 4]>,
    ) -> InspectOptions {
        let (export_width, export_height) = export_size(export, self);
        let mut options = InspectOptions {
            dark: self.dark.get(),
            paper: self.store.document.meta.paper.clone(),
            export_width,
            export_height,
            ..InspectOptions::default()
        };
        match scope {
            InspectScope::Full => {}
            InspectScope::Selection => {
                options.only_ids = Some(selection.to_vec());
            }
            InspectScope::Region => {
                options.region = region.map(|r| [r[0], r[1], r[2] - r[0], r[3] - r[1]]);
            }
        }
        options
    }

    /// Scan the drawing (or the chosen part of it) and replace the cached report.
    /// This is the only place the engine runs outside fix revalidation.
    pub fn run_inspect(&mut self) {
        let (scope, export) = (self.inspect.scope, self.inspect.export);
        let selection = self.selected.clone();
        let region = self.region_world();
        if scope == InspectScope::Selection && selection.is_empty() {
            self.inspect.report = None;
            self.inspect.scanned_revision = None;
            self.inspect.armed = None;
            self.inspect.preview = None;
            self.inspect.fix_refusals.clear();
            self.inspect.message = "Select an element first, then inspect the selection.".into();
            return;
        }
        if scope == InspectScope::Region && region.is_none() {
            self.inspect.report = None;
            self.inspect.scanned_revision = None;
            self.inspect.armed = None;
            self.inspect.preview = None;
            self.inspect.fix_refusals.clear();
            self.inspect.message =
                "Mark a region with the Region tool (Z) first, then inspect it.".into();
            return;
        }
        let options = self.scan_options(scope, export, &selection, region);
        let target = self.editor_inspect_target();
        let export_size_bits = (
            options.export_width.map(|n| n.to_bits()),
            options.export_height.map(|n| n.to_bits()),
        );
        let report = inspect_document_for_target(&self.store.document, target, &options);
        let counts = (
            report.count(Severity::Blocking),
            report.count(Severity::Warning),
            report.count(Severity::Info),
            report.elements_checked,
        );
        let truncated = report.truncated;
        let panel = &mut self.inspect;
        panel.report = Some(report);
        panel.scanned_revision = Some(self.store.revision);
        panel.scanned_scope = scope;
        panel.scanned_export = export;
        panel.scanned_selection = selection;
        panel.scanned_region = region.map(|r| [r[0], r[1], r[2] - r[0], r[3] - r[1]]);
        panel.scanned_target = Some(target);
        panel.scanned_dark = options.dark;
        panel.scanned_paper = options.paper.clone();
        panel.scanned_export_size = export_size_bits;
        panel.shown = PAGE_FINDINGS;
        panel.armed = None;
        panel.preview = None;
        panel.fix_refusals.clear();
        let still_there = panel.selected.as_ref().is_some_and(|key| {
            panel
                .report
                .as_ref()
                .is_some_and(|r| r.findings.iter().any(|f| &key_of(f) == key))
        });
        if panel.selected.is_some() && !still_there {
            panel.selected = None;
        }
        panel.message = format!(
            "{} inspected: {} blocking, {} {}, {} {} across {} {}",
            scope.label(),
            counts.0,
            counts.1,
            if counts.1 == 1 { "warning" } else { "warnings" },
            counts.2,
            if counts.2 == 1 { "note" } else { "notes" },
            counts.3,
            if counts.3 == 1 { "element" } else { "elements" }
        );
        if truncated {
            panel
                .message
                .push_str(" The inspection was truncated, so this is not a complete clean bill.");
        }
    }

    /// The cached report's findings after the severity and category filters.
    /// Filtering never rescans.
    pub fn inspect_filtered(&self) -> Vec<&Finding> {
        let Some(report) = &self.inspect.report else {
            return Vec::new();
        };
        let panel = &self.inspect;
        report
            .findings
            .iter()
            .filter(|f| panel.min_severity.is_none_or(|min| f.severity >= min))
            .filter(|f| panel.category.is_none_or(|c| category_of(&f.code) == c))
            .collect()
    }

    /// How many filtered findings the list currently shows.
    pub fn inspect_shown(&self) -> usize {
        self.inspect.shown.min(self.inspect_filtered().len())
    }

    /// Show the next page of filtered findings.
    pub fn inspect_show_more(&mut self) {
        self.inspect.shown = self.inspect.shown.saturating_add(PAGE_FINDINGS);
    }

    /// Cycle the severity filter: all, blocking only, blocking and warnings.
    pub fn cycle_inspect_severity(&mut self) {
        self.inspect.min_severity = match self.inspect.min_severity {
            None => Some(Severity::Blocking),
            Some(Severity::Blocking) => Some(Severity::Warning),
            Some(_) => None,
        };
        self.inspect.shown = PAGE_FINDINGS;
    }

    /// Cycle the category filter through the categories the report contains.
    pub fn cycle_inspect_category(&mut self) {
        let present: Vec<&'static str> = CATEGORIES
            .iter()
            .copied()
            .filter(|c| {
                self.inspect
                    .report
                    .as_ref()
                    .is_some_and(|r| r.findings.iter().any(|f| category_of(&f.code) == *c))
            })
            .collect();
        self.inspect.category = match self.inspect.category {
            None => present.first().copied(),
            Some(current) => match present.iter().position(|c| *c == current) {
                Some(i) if i + 1 < present.len() => Some(present[i + 1]),
                _ => None,
            },
        };
        self.inspect.shown = PAGE_FINDINGS;
        self.inspect.armed = None;
        self.inspect.preview = None;
    }

    /// Set the scope and mark the report stale; the next Refresh (or reopening
    /// the panel) rescans under it.
    pub fn set_inspect_scope(&mut self, scope: InspectScope) {
        self.inspect.scope = scope;
        self.inspect.armed = None;
        self.inspect.preview = None;
        if scope == InspectScope::Selection && self.selected.is_empty() {
            self.inspect.message =
                "Select an element first, then press Refresh to inspect the selection.".into();
        } else if scope == InspectScope::Region && self.region_world().is_none() {
            self.inspect.message =
                "Mark a region with the Region tool (Z) first, then press Refresh.".into();
        }
    }

    /// Cycle the export size the detail checks assume.
    pub fn cycle_inspect_export(&mut self) {
        self.inspect.export = match self.inspect.export {
            InspectExport::Dialog => InspectExport::Default,
            InspectExport::Default => InspectExport::Large,
            InspectExport::Large => InspectExport::Dialog,
        };
        self.inspect.armed = None;
        self.inspect.preview = None;
    }

    /// The filtered finding at index, if there is one.
    fn filtered_at(&self, index: usize) -> Option<Finding> {
        self.inspect_filtered().get(index).map(|f| (*f).clone())
    }

    /// Select a finding's elements on the canvas, as a preview. Claimed elements
    /// are left out, as everywhere else in the editor.
    fn preview_finding(&mut self, finding: &Finding) {
        let ids: Vec<String> = finding
            .ids
            .iter()
            .filter(|id| self.store.document.elements.iter().any(|e| &e.id == *id))
            .cloned()
            .collect();
        self.selected = ids;
        self.drop_claimed_selection();
        self.inspect.selected = Some(key_of(finding));
        self.inspect.armed = None;
        self.inspect.preview = None;
        if self.inspect.scanned_scope == InspectScope::Selection {
            // The report was scanned for the selection that previewing replaces;
            // track the preview so it does not read as stale.
            self.inspect.scanned_selection = self.selected.clone();
        }
    }

    /// Preview the filtered finding at index: select its elements, without
    /// moving the view.
    pub fn inspect_select(&mut self, index: usize) {
        let Some(finding) = self.filtered_at(index) else {
            return;
        };
        self.preview_finding(&finding);
    }

    /// Preview a finding and bring it into the unobstructed part of the window,
    /// clear of the inspector panel itself.
    pub fn inspect_go(&mut self, index: usize) {
        let Some(finding) = self.filtered_at(index) else {
            return;
        };
        self.preview_finding(&finding);
        self.focus_finding(&finding);
    }

    /// Move the view so the finding sits in the unobstructed rect.
    fn focus_finding(&mut self, finding: &Finding) {
        if let Some(rect) = finding_focus_rect(&self.store.document, finding) {
            self.focus_world_rect(rect);
        } else if let Some(at) = finding.at {
            self.focus_world(at);
        }
    }

    /// The next filtered finding, wrapping around; its elements are previewed
    /// and focused. Does nothing without a report or a match.
    pub fn inspect_next(&mut self) {
        self.inspect_step(true);
    }

    /// The previous filtered finding, wrapping around.
    pub fn inspect_prev(&mut self) {
        self.inspect_step(false);
    }

    fn inspect_step(&mut self, forward: bool) {
        let filtered = self.inspect_filtered();
        if filtered.is_empty() {
            return;
        }
        let current = self
            .inspect
            .selected
            .as_ref()
            .and_then(|key| filtered.iter().position(|f| &key_of(f) == key));
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => filtered.len() - 1,
            (Some(i), true) => (i + 1) % filtered.len(),
            (Some(i), false) => (i + filtered.len() - 1) % filtered.len(),
        };
        self.inspect_go(next);
    }

    /// Whether a finding may be edited at all: every element it touches exists
    /// and is unlocked, nothing is claimed, and the drawing is editable.
    /// Returns why not, when it may not.
    fn fix_refusal(&self, touched: &[String]) -> Option<String> {
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            return Some(message);
        }
        if self.versions.preview.is_some() {
            return Some("Close the version preview to edit".into());
        }
        for id in touched {
            match self.store.document.elements.iter().find(|e| &e.id == id) {
                Some(e) if e.locked => {
                    return Some(format!("{id} is locked; unlock it to apply this fix"));
                }
                Some(_) => {}
                None => return Some(format!("{id} is no longer in the drawing")),
            }
        }
        if let Some(claim) = self.claims.blocking_ids(touched) {
            return Some(format!(
                "{} is being worked on ({})",
                touched.join(", "),
                claim.label
            ));
        }
        None
    }

    /// The options the cached report was scanned under, rebuilt from the
    /// snapshot, for revalidating a fix against the same settings.
    fn scanned_options(&self) -> (InspectTarget, InspectOptions) {
        let panel = &self.inspect;
        let target = panel
            .report
            .as_ref()
            .map(|r| r.target)
            .unwrap_or_else(|| self.editor_inspect_target());
        let options = self.scan_options(
            panel.scanned_scope,
            panel.scanned_export,
            &panel.scanned_selection,
            panel
                .scanned_region
                .map(|r| [r[0], r[1], r[0] + r[2], r[1] + r[3]]),
        );
        (target, options)
    }

    /// Build and verify a fix for `finding` on a clone of the live drawing.
    /// Ok(preview) only when the clone inspection proves the finding clears,
    /// what is drawn actually changes, and no new blocking finding appears;
    /// Err(reason) is advice a person (or a later AI repair) can act on, never
    /// a confirmable action. Validation runs here, on the Apply press, never
    /// per row per frame.
    fn build_fix_preview(&self, finding: &Finding) -> Result<FixPreview, String> {
        let (target, options) = self.scanned_options();
        if self.editor_inspect_target() != target {
            return Err(
                "The inspection target changed since this report was scanned; press Refresh, then try again."
                    .into(),
            );
        }
        let fresh = inspect_document_for_target(&self.store.document, target, &options);
        if fresh.truncated {
            return Err(
                "This inspection was truncated, so a fix cannot be verified complete; narrow the scope or refresh before applying."
                    .into(),
            );
        }
        let Some(fresh_finding) = fresh
            .findings
            .iter()
            .find(|f| f.code == finding.code && f.ids == finding.ids)
        else {
            return Err("That problem is no longer there; the list has been refreshed.".into());
        };
        if !fix_is_concrete(&fresh_finding.fix) {
            return Err(fix_summary(&fresh_finding.fix));
        }
        let mut next = self.store.document.clone();
        let touched = apply_fix_to_document(&mut next, &fresh_finding.fix)
            .map_err(|reason| format!("No safe automatic fix here: {reason}"))?;
        if touched.is_empty() {
            return Err("This finding has no automatic fix; see its remedy above.".into());
        }
        if let Some(reason) = self.fix_refusal(&touched) {
            return Err(reason);
        }
        if rendered_fingerprint(&self.store.document, &touched)
            == rendered_fingerprint(&next, &touched)
        {
            return Err(format!(
                "Moving {} would not change what is drawn (a bound connector's ends resolve from its targets), so this is not offered as a fix. Reroute or rebind it, or repair that place directly.",
                touched.join(", ")
            ));
        }
        let clone_report = inspect_document_for_target(&next, target, &options);
        if clone_report.truncated {
            return Err(
                "The proposed fix could not be verified completely (the check was truncated), so it is not offered. Narrow the scope or repair this one by hand."
                    .into(),
            );
        }
        if clone_report
            .findings
            .iter()
            .any(|f| f.code == finding.code && f.ids == finding.ids)
        {
            return Err(
                "The suggested change does not clear this problem, so it is not offered as a fix; repair it directly or see its remedy above."
                    .into(),
            );
        }
        let baseline: HashSet<(String, Vec<String>)> = fresh
            .blocking()
            .iter()
            .map(|f| (f.code.clone(), f.ids.clone()))
            .collect();
        if let Some(created) = clone_report
            .blocking()
            .iter()
            .find(|f| !baseline.contains(&(f.code.clone(), f.ids.clone())))
        {
            return Err(format!(
                "The suggested change would create a new problem ({} on {}), so it was not applied. Repair these one at a time instead.",
                created.code,
                created.ids.join(", ")
            ));
        }
        let before_index = crate::geometry::Index::new(&self.store.document);
        let after_index = crate::geometry::Index::new(&next);
        let mut changes = Vec::new();
        for id in &touched {
            if let (Some(before_e), Some(after_e)) = (
                self.store.document.elements.iter().find(|e| &e.id == id),
                next.elements.iter().find(|e| &e.id == id),
            ) {
                let bb = crate::geometry::bounds(&before_index, before_e);
                let aa = crate::geometry::bounds(&after_index, after_e);
                changes.push(PreviewChange {
                    id: id.clone(),
                    before: [bb[0], bb[1], bb[2] - bb[0], bb[3] - bb[1]],
                    after: [aa[0], aa[1], aa[2] - aa[0], aa[3] - aa[1]],
                });
            }
        }
        Ok(FixPreview {
            code: finding.code.clone(),
            ids: finding.ids.clone(),
            revision: self.store.revision,
            target,
            touched,
            summary: fix_summary(&fresh_finding.fix),
            changes,
            document: next,
        })
    }

    /// Apply or preview the suggested fix for the filtered finding at index.
    ///
    /// Two presses: the first builds and verifies the fix on a clone and
    /// holds it as a non-destructive preview (selecting and focusing the
    /// elements, recording the actual before/after geometry); the second
    /// revalidates against the current drawing and commits as one undo step.
    /// Returns whether the drawing changed.
    pub fn inspect_apply(&mut self, index: usize) -> bool {
        let Some(finding) = self.filtered_at(index) else {
            return false;
        };
        // Suggesting scenes changes no drawing content: it leaves ghosts to
        // apply or discard, through the Scenes controls.
        if finding.fix.get("tool").and_then(|t| t.as_str()) == Some("scenes")
            && finding.fix.get("suggest").is_some()
        {
            self.suggest_scenes();
            self.inspect.message = "Suggested scenes are shown as ghosts. Apply or discard them with the Scenes controls.".into();
            return false;
        }
        let key = key_of(&finding);
        let confirming = self
            .inspect
            .preview
            .as_ref()
            .is_some_and(|p| p.code == finding.code && p.ids == finding.ids);
        if confirming {
            return self.confirm_fix_preview();
        }
        match self.build_fix_preview(&finding) {
            Ok(preview) => {
                let summary = preview.summary.clone();
                self.preview_finding(&finding);
                self.focus_finding(&finding);
                self.inspect.fix_refusals.remove(&key);
                self.inspect.armed = Some(key);
                self.inspect.preview = Some(preview);
                self.inspect.message = format!(
                    "Previewing the actual change: {summary}. Press Confirm apply to make this one change (Ctrl+Z undoes it), or Cancel to discard the preview."
                );
                false
            }
            Err(reason) => {
                self.inspect.preview = None;
                self.inspect.armed = None;
                let stale = reason.contains("no longer there");
                self.inspect.fix_refusals.insert(key, reason.clone());
                if stale {
                    self.run_inspect();
                }
                self.inspect.message = reason;
                false
            }
        }
    }

    /// Commit the held preview, after revalidating it against the current
    /// revision, target and finding identity (locks, claims, read-only and
    /// the clone verification all run again). Any staleness discards it.
    fn confirm_fix_preview(&mut self) -> bool {
        let Some(preview) = self.inspect.preview.clone() else {
            return false;
        };
        if preview.revision != self.store.revision {
            self.inspect.preview = None;
            self.inspect.armed = None;
            self.inspect.message =
                "The drawing changed since this preview was built, so it was discarded. Press Apply fix again to preview against the current drawing."
                    .into();
            return false;
        }
        let Some(finding) = self.inspect.report.as_ref().and_then(|report| {
            report
                .findings
                .iter()
                .find(|f| f.code == preview.code && f.ids == preview.ids)
                .cloned()
        }) else {
            self.inspect.preview = None;
            self.inspect.armed = None;
            self.run_inspect();
            self.inspect.message =
                "That problem is no longer there; the list has been refreshed.".into();
            return false;
        };
        let rebuilt = match self.build_fix_preview(&finding) {
            Ok(rebuilt) => rebuilt,
            Err(reason) => {
                self.inspect.preview = None;
                self.inspect.armed = None;
                if reason.contains("no longer there") {
                    self.run_inspect();
                    self.inspect.message =
                        "That problem is no longer there; the list has been refreshed.".into();
                } else {
                    self.inspect.message = reason;
                }
                return false;
            }
        };
        let touched = rebuilt.touched.clone();
        self.inspect.preview = None;
        self.inspect.armed = None;
        if !self.commit(rebuilt.document) {
            self.inspect.message =
                "The fix was not applied; the drawing refused the change.".into();
            return false;
        }
        self.status = "Inspector fix applied \u{00b7} Ctrl+Z to undo".into();
        self.selected = touched
            .iter()
            .filter(|id| self.store.document.elements.iter().any(|e| &e.id == *id))
            .cloned()
            .collect();
        self.run_inspect();
        let remaining = self
            .inspect
            .report
            .as_ref()
            .map_or(0, |r| r.count(Severity::Blocking));
        self.inspect.message = format!(
            "Fix applied as one undo step. {} blocking {} left.",
            remaining,
            if remaining == 1 {
                "problem"
            } else {
                "problems"
            }
        );
        true
    }

    /// The verified fix preview held for confirmation, if any: its finding
    /// identity, revision, target, touched elements with actual before/after
    /// geometry, and the full proposed document. Later scoped repair builds
    /// on this state instead of trusting a stale row.
    pub fn inspect_preview(&self) -> Option<&FixPreview> {
        self.inspect.preview.as_ref()
    }

    /// Discard the held fix preview without touching the drawing.
    pub fn cancel_inspect_preview(&mut self) -> bool {
        if self.inspect.preview.is_some() {
            self.inspect.preview = None;
            self.inspect.armed = None;
            self.inspect.message = "Preview discarded; nothing was changed.".into();
            true
        } else {
            false
        }
    }

    /// Why the filtered finding at index has no confirmable automatic fix, if
    /// that was established this session. The row shows this as advice (and
    /// leaves room for a later Ask-AI action) instead of a misleading confirm.
    pub fn inspect_refusal(&self, index: usize) -> Option<String> {
        let finding = self.filtered_at(index)?;
        self.inspect.fix_refusals.get(&key_of(&finding)).cloned()
    }

    /// Whether the filtered finding at index has a verified preview held for
    /// confirming. Only a preview that passed clone verification arms this.
    pub fn inspect_armed(&self, index: usize) -> bool {
        self.filtered_at(index).is_some_and(|f| {
            self.inspect
                .preview
                .as_ref()
                .is_some_and(|p| p.code == f.code && p.ids == f.ids)
        })
    }

    /// Whether the filtered finding at index is the previewed one.
    pub fn inspect_previews(&self, index: usize) -> bool {
        self.filtered_at(index)
            .is_some_and(|f| self.inspect.selected.as_ref() == Some(&key_of(&f)))
    }

    /// Whether a finding can be applied at all (a concrete fix, no action-only
    /// remedy, and no recorded refusal that it cannot be verified safely),
    /// ignoring locked and claimed state, which the apply press checks.
    pub fn inspect_fixable(&self, index: usize) -> bool {
        self.filtered_at(index).is_some_and(|f| {
            fix_is_concrete(&f.fix) && !self.inspect.fix_refusals.contains_key(&key_of(&f))
        })
    }
}

/// What is actually drawn for these elements: drawing order, resolved bounds
/// and connector paths, labels and the style fields that paint them. A fix
/// that only moves a bound connector's stored coordinates leaves this
/// unchanged (its ends resolve from its targets) and must not be offered.
fn rendered_fingerprint(document: &Document, ids: &[String]) -> Vec<String> {
    let index = crate::geometry::Index::new(document);
    ids.iter()
        .map(|id| {
            let Some(pos) = document.elements.iter().position(|e| &e.id == id) else {
                return format!("{id}:missing");
            };
            let e = &document.elements[pos];
            let b = crate::geometry::bounds(&index, e);
            let mut s = format!(
                "{id}@{pos} bounds={:?} kind={} label={:?} stroke={} fill={} fill_style={:?} stroke_width={} opacity={} font_size={:?} text_color={:?} dash={:?} route={:?}",
                b.map(|v| v.to_bits()),
                e.kind,
                e.label,
                e.style.stroke,
                e.style.fill,
                e.style.fill_style,
                e.style.stroke_width.to_bits(),
                e.style.opacity.to_bits(),
                e.style.font_size.map(|v| v.to_bits()),
                e.style.text_color,
                e.style.dash,
                e.style.route,
            );
            if matches!(e.kind.as_str(), "arrow" | "line" | "freehand") {
                for line in crate::canvas_api::geometry::lines(document, e) {
                    for p in line {
                        s.push_str(&format!("({},{})", p[0].to_bits(), p[1].to_bits()));
                    }
                    s.push('|');
                }
            }
            s
        })
        .collect()
}

/// The world rect ([left, top, right, bottom]) a finding is about: its own
/// rect, else the bounds of its elements, else a small square at its point.
fn finding_focus_rect(document: &Document, finding: &Finding) -> Option<[f32; 4]> {
    if let Some([x, y, w, h]) = finding.rect {
        return Some([x, y, x + w, y + h]);
    }
    let mut bounds: Option<[f32; 4]> = None;
    for id in &finding.ids {
        if let Some(e) = document.elements.iter().find(|e| &e.id == id) {
            let [x, y, w, h] = element_bounds(document, e);
            let corners = [x, y, x + w, y + h];
            bounds = Some(match bounds {
                None => corners,
                Some(b) => [
                    b[0].min(corners[0]),
                    b[1].min(corners[1]),
                    b[2].max(corners[2]),
                    b[3].max(corners[3]),
                ],
            });
        }
    }
    bounds.or_else(|| {
        finding.at.map(|[x, y]| {
            let pad = 24.0;
            [x - pad, y - pad, x + pad, y + pad]
        })
    })
}

/// Whether a finding's fix names a concrete change (rather than advice in words).
fn fix_is_concrete(fix: &serde_json::Value) -> bool {
    match fix.get("tool").and_then(|t| t.as_str()) {
        Some("revise") => fix.as_object().is_some_and(|o| {
            ["replace", "style", "move", "front"]
                .iter()
                .any(|k| o.contains_key(*k))
        }),
        Some("layout_align") => fix.get("ids").is_some(),
        Some("scenes") => fix.get("delete").is_some() || fix.get("suggest").is_some(),
        _ => false,
    }
}

/// A one-line account of what a fix would do, for the panel and the preview press.
pub fn fix_summary(fix: &serde_json::Value) -> String {
    if let Some(action) = fix.get("action").and_then(|v| v.as_str()) {
        return action.to_owned();
    }
    let strings = |v: Option<&serde_json::Value>| -> String {
        v.and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|i| i.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let number = |v: Option<&serde_json::Value>| -> String {
        v.and_then(|v| v.as_f64())
            .map(|n| trim_number(n as f32))
            .unwrap_or_default()
    };
    match fix.get("tool").and_then(|t| t.as_str()) {
        Some("revise") => {
            if let Some(replace) = fix.get("replace").and_then(|v| v.as_array()) {
                return replace
                    .iter()
                    .map(|item| {
                        let id = item["id"].as_str().unwrap_or("?");
                        if item.get("points").is_some() {
                            format!("Reroute {id} around the obstacle")
                        } else if let Some(size) = item.get("box").and_then(|b| b.as_array()) {
                            format!(
                                "Grow {id} to {}\u{d7}{}",
                                number(size.first()),
                                number(size.get(1))
                            )
                        } else {
                            format!("Resize {id}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
            }
            if let Some(style) = fix.get("style").and_then(|v| v.as_array()) {
                return style
                    .iter()
                    .map(|item| {
                        let ids = strings(item.get("ids"));
                        if item.get("font_size").is_some() {
                            format!(
                                "Set the font size of {ids} to {}",
                                number(item.get("font_size"))
                            )
                        } else if item.get("text_color").is_some() {
                            format!(
                                "Set the text colour of {ids} to {}",
                                item["text_color"].as_str().unwrap_or("?")
                            )
                        } else if item.get("color").is_some() {
                            format!(
                                "Set the colour of {ids} to {}",
                                item["color"].as_str().unwrap_or("?")
                            )
                        } else if item.get("size").is_some() {
                            format!("Thicken {ids} to {}", number(item.get("size")))
                        } else {
                            format!("Restyle {ids}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
            }
            if let Some(moves) = fix.get("move").and_then(|v| v.as_array()) {
                return moves
                    .iter()
                    .map(|item| format!("Move {} clear", strings(item.get("ids"))))
                    .collect::<Vec<_>>()
                    .join("; ");
            }
            if fix.get("front").is_some() {
                return format!("Bring {} to the front", strings(fix.get("front")));
            }
            "Apply the suggested revision".into()
        }
        Some("layout_align") => format!(
            "Space {} evenly {}",
            strings(fix.get("ids")),
            if fix.get("mode").and_then(|v| v.as_str()) == Some("distribute_v") {
                "vertically"
            } else {
                "horizontally"
            }
        ),
        Some("scenes") => {
            if fix.get("suggest").is_some() {
                "Suggest scenes for the uncovered drawing".into()
            } else {
                format!("Delete the empty scene {}", strings(fix.get("delete")))
            }
        }
        _ => "See the remedy above".into(),
    }
}

fn trim_number(n: f32) -> String {
    let n = round2(n);
    if n == n.trunc() {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn element_mut<'a>(document: &'a mut Document, id: &str) -> Result<&'a mut Element, String> {
    document
        .elements
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("{id} is no longer in the drawing"))
}

fn id_list(value: &serde_json::Value, what: &str) -> Result<Vec<String>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("{what} must be a list"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{what} must name elements by id"))
        })
        .collect()
}

fn pair(value: &serde_json::Value, what: &str) -> Result<[f32; 2], String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("{what} must be a pair"))?;
    let number = |v: Option<&serde_json::Value>| -> Result<f32, String> {
        v.and_then(|v| v.as_f64())
            .map(|n| n as f32)
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("{what} must be finite numbers"))
    };
    Ok([number(items.first())?, number(items.get(1))?])
}

/// Write a rerouted line into an element, as the revise tool does for points:
/// bounds come from the line, points are stored locally, recorded timing goes.
fn set_points(e: &mut Element, points: &[[f32; 2]]) -> Result<(), String> {
    if points.len() < 2 {
        return Err("the reroute needs at least two points".into());
    }
    let mut kept: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for p in points {
        if kept.last() != Some(p) {
            kept.push(*p);
        }
    }
    if kept.len() == 1 {
        kept.push([kept[0][0] + 0.5, kept[0][1] + 0.5]);
    }
    let left = kept.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let top = kept.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let right = kept.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
    let bottom = kept.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
    e.x = round2(left);
    e.y = round2(top);
    e.w = round2(right - left);
    e.h = round2(bottom - top);
    e.points = kept
        .iter()
        .map(|p| [round2(p[0] - e.x), round2(p[1] - e.y)])
        .collect();
    e.d = None;
    e.pressure.clear();
    e.time_ms.clear();
    e.tilt.clear();
    Ok(())
}

fn move_with_offsets(
    document: &mut Document,
    offsets: &HashMap<String, [f32; 2]>,
) -> Result<Vec<String>, String> {
    let base = document.clone();
    crate::objects::move_carrying(&base, document, offsets)
}

/// Apply one concrete engine fix to a document clone, returning every element
/// id it touched (including carried children). Mirrors the revise and
/// layout_align tools for exactly the shapes the inspector emits; anything else
/// is refused rather than guessed at.
pub fn apply_fix_to_document(
    document: &mut Document,
    fix: &serde_json::Value,
) -> Result<Vec<String>, String> {
    let tool = fix.get("tool").and_then(|t| t.as_str()).ok_or_else(|| {
        "this finding has advice in words, not a change that can be applied".to_string()
    })?;
    let mut touched: Vec<String> = Vec::new();
    let mut touch = |ids: &[String]| {
        for id in ids {
            if !touched.contains(id) {
                touched.push(id.clone());
            }
        }
    };
    match tool {
        "revise" => {
            if let Some(replace) = fix.get("replace") {
                for item in replace.as_array().ok_or("replace must be a list")? {
                    let id = item
                        .get("id")
                        .and_then(|v| v.as_str())
                        .ok_or("replace needs an id")?;
                    if let Some(points) = item.get("points") {
                        let raw = points.as_array().ok_or("points must be a list")?;
                        let mut parsed = Vec::with_capacity(raw.len());
                        for p in raw {
                            parsed.push(pair(p, "points")?);
                        }
                        let e = element_mut(document, id)?;
                        if !matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
                            return Err(format!("{id} is a {}, which has no points", e.kind));
                        }
                        set_points(e, &parsed)?;
                    } else {
                        let e = element_mut(document, id)?;
                        if let Some(at) = item.get("at") {
                            let [x, y] = pair(at, "at")?;
                            e.x = x;
                            e.y = y;
                        }
                        if let Some(size) = item.get("box") {
                            let [w, h] = pair(size, "box")?;
                            if w <= 0.0 || h <= 0.0 {
                                return Err("the suggested box must be bigger than nothing".into());
                            }
                            e.w = w;
                            e.h = h;
                        }
                    }
                    touch(std::slice::from_ref(&id.to_owned()));
                }
            }
            if let Some(style) = fix.get("style") {
                for item in style.as_array().ok_or("style must be a list")? {
                    let ids = id_list(item.get("ids").ok_or("style needs ids")?, "ids")?;
                    for id in &ids {
                        let e = element_mut(document, id)?;
                        if let Some(v) = item.get("font_size").and_then(|v| v.as_f64()) {
                            let v = v as f32;
                            if !v.is_finite() || v < 1.0 {
                                return Err("the suggested font size is out of range".into());
                            }
                            e.style.font_size = Some(v);
                        }
                        if let Some(v) = item.get("text_color").and_then(|v| v.as_str()) {
                            e.style.text_color = Some(v.to_owned());
                        }
                        if let Some(v) = item.get("color").and_then(|v| v.as_str()) {
                            if e.kind == "text" {
                                e.style.text_color = Some(v.to_owned());
                            }
                            e.style.stroke = v.to_owned();
                        }
                        if let Some(v) = item.get("size").and_then(|v| v.as_f64()) {
                            let v = v as f32;
                            if !v.is_finite() || !(0.1..=100.0).contains(&v) {
                                return Err("the suggested stroke width is out of range".into());
                            }
                            if e.kind == "text" {
                                e.style.font_size = Some(v.max(1.0));
                            } else {
                                e.style.stroke_width = v;
                            }
                        }
                    }
                    touch(&ids);
                }
            }
            if let Some(moves) = fix.get("move") {
                for item in moves.as_array().ok_or("move must be a list")? {
                    let ids = id_list(item.get("ids").ok_or("move needs ids")?, "ids")?;
                    let by = pair(item.get("by").ok_or("move needs by")?, "by")?;
                    for id in &ids {
                        element_mut(document, id)?;
                    }
                    let offsets: HashMap<String, [f32; 2]> =
                        ids.iter().map(|id| (id.clone(), by)).collect();
                    let moved = move_with_offsets(document, &offsets)?;
                    touch(&moved);
                }
            }
            if let Some(front) = fix.get("front") {
                let ids = id_list(front, "front")?;
                for id in &ids {
                    element_mut(document, id)?;
                }
                let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
                let (mut moved, mut rest): (Vec<Element>, Vec<Element>) = document
                    .elements
                    .drain(..)
                    .partition(|e| wanted.contains(e.id.as_str()));
                rest.append(&mut moved);
                document.elements = rest;
                touch(&ids);
            }
        }
        "layout_align" => {
            let ids = id_list(fix.get("ids").ok_or("layout_align needs ids")?, "ids")?;
            let horizontal = match fix.get("mode").and_then(|v| v.as_str()) {
                Some("distribute_h") => true,
                Some("distribute_v") => false,
                other => return Err(format!("unsupported layout mode {other:?}")),
            };
            let bounds: Vec<(String, [f32; 4])> = ids
                .iter()
                .map(|id| {
                    let e = document
                        .elements
                        .iter()
                        .find(|e| &e.id == id)
                        .ok_or_else(|| format!("{id} is no longer in the drawing"))?;
                    Ok((
                        id.clone(),
                        crate::objects::corners(element_bounds(document, e)),
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let offsets: HashMap<String, [f32; 2]> =
                crate::objects::distribute_offsets(&bounds, horizontal)
                    .into_iter()
                    .map(|(id, along)| {
                        (
                            id,
                            if horizontal {
                                [along, 0.0]
                            } else {
                                [0.0, along]
                            },
                        )
                    })
                    .collect();
            if offsets.is_empty() {
                return Err("distributing needs at least three elements".into());
            }
            let moved = move_with_offsets(document, &offsets)?;
            touch(&moved);
        }
        "scenes" => {
            if let Some(delete) = fix.get("delete") {
                let ids = id_list(delete, "delete")?;
                for id in &ids {
                    let e = element_mut(document, id)?;
                    if e.kind != "scene" {
                        return Err(format!("{id} is not a scene, so it cannot be deleted here"));
                    }
                }
                let gone: HashSet<&str> = ids.iter().map(String::as_str).collect();
                document.elements.retain(|e| !gone.contains(e.id.as_str()));
                touch(&ids);
            } else if fix.get("suggest").is_some() {
                return Err("suggesting scenes is a preview, not a direct change".into());
            } else {
                return Err("unsupported scenes fix".into());
            }
        }
        other => return Err(format!("unsupported fix tool {other:?}")),
    }
    Ok(touched)
}

/// Whether the inspector would refuse a fix on this document before trying:
/// read-only feature tags, a version preview, or a modal up. Claims and locks
/// are per finding and checked when a fix is applied.
pub fn inspect_edit_blocked(state: &AppState) -> Option<String> {
    if state.modal != Modal::None {
        return Some("Close the open dialog to apply a fix".into());
    }
    crate::scene::read_only_refusal(&state.store.document).or_else(|| {
        state
            .versions
            .preview
            .is_some()
            .then(|| "Close the version preview to edit".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rect_at, state};
    use serde_json::json;

    fn clipped(s: &mut AppState) {
        let mut e = rect_at("tiny", 40.0, 40.0);
        e.w = 160.0;
        e.h = 30.0;
        e.label = Some("Quarterly results".into());
        e.style.font_size = Some(40.0);
        s.store.document.elements.push(e);
    }

    fn clipped_index(s: &AppState) -> usize {
        s.inspect_filtered()
            .iter()
            .position(|f| f.code == "text_clipped" && f.ids == ["tiny"])
            .expect("clipped finding")
    }

    #[test]
    fn categories_group_every_engine_code() {
        assert_eq!(category_of("text_clipped"), "Text");
        assert_eq!(category_of("connector_crosses_shape"), "Connectors");
        assert_eq!(category_of("low_contrast"), "Contrast");
        assert_eq!(category_of("excessive_detail"), "Export detail");
        assert_eq!(category_of("something_new"), "Other");
    }

    #[test]
    fn scanning_is_cached_until_revision_changes() {
        let mut s = state();
        clipped(&mut s);
        s.run_inspect();
        let first = s.inspect.report.as_ref().unwrap().total;
        assert!(first >= 1);
        // Mutating the document behind the store's back does not rescan: the
        // cached report still describes the scanned revision.
        s.store.document.elements.clear();
        assert_eq!(s.inspect.report.as_ref().unwrap().total, first);
        assert!(
            !s.inspect_stale(),
            "same revision reads fresh until a commit"
        );
        s.store.revision += 1;
        assert!(s.inspect_stale());
    }

    #[test]
    fn selection_scope_only_reports_on_the_selection() {
        let mut s = state();
        clipped(&mut s);
        s.store.document.elements.push(rect_at("ok", 400.0, 40.0));
        s.selected = vec!["ok".into()];
        s.inspect.scope = InspectScope::Selection;
        s.run_inspect();
        let report = s.inspect.report.as_ref().unwrap();
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.ids.iter().any(|id| id == "ok")),
            "{:?}",
            report.findings.iter().map(|f| &f.ids).collect::<Vec<_>>()
        );
        s.selected = vec!["tiny".into()];
        s.run_inspect();
        assert!(
            s.inspect
                .report
                .as_ref()
                .unwrap()
                .findings
                .iter()
                .any(|f| f.code == "text_clipped" && f.ids == ["tiny"])
        );
    }

    #[test]
    fn applying_a_clipped_text_fix_grows_the_box_in_one_undo_step() {
        let mut s = state();
        clipped(&mut s);
        s.run_inspect();
        let index = clipped_index(&s);
        assert!(!s.inspect_apply(index), "first press only previews");
        assert_eq!(s.selected, vec!["tiny".to_string()], "preview selects it");
        assert!(s.inspect_apply(index), "second press applies");
        let grown = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "tiny")
            .unwrap()
            .h;
        assert!(grown > 30.0, "box grew to {grown}");
        assert!(s.store.undo(), "the fix is one undo step");
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == "tiny")
                .unwrap()
                .h,
            30.0
        );
    }

    #[test]
    fn a_locked_element_refuses_its_fix_without_touching_the_drawing() {
        let mut s = state();
        clipped(&mut s);
        s.store.document.elements[0].locked = true;
        s.run_inspect();
        let index = clipped_index(&s);
        s.inspect_apply(index);
        assert!(!s.inspect_apply(index));
        assert!(
            s.inspect.message.contains("locked"),
            "{}",
            s.inspect.message
        );
        assert_eq!(s.store.document.elements[0].h, 30.0);
        assert!(!s.store.can_undo(), "nothing was committed");
    }

    #[test]
    fn a_claimed_element_refuses_its_fix() {
        let mut s = state();
        clipped(&mut s);
        let claim = s
            .claims
            .request(
                &s.store.document,
                crate::claims::Holder::Run {
                    session: "test".into(),
                },
                crate::claims::Area::Whole,
                "AI run",
                true,
            )
            .unwrap();
        assert_eq!(claim, 1);
        s.run_inspect();
        let index = clipped_index(&s);
        s.inspect_apply(index);
        assert!(!s.inspect_apply(index));
        assert!(
            s.inspect.message.contains("being worked on"),
            "{}",
            s.inspect.message
        );
        assert_eq!(s.store.document.elements[0].h, 30.0);
    }

    #[test]
    fn a_stale_fix_is_revalidated_away() {
        let mut s = state();
        clipped(&mut s);
        s.run_inspect();
        let index = clipped_index(&s);
        s.inspect_apply(index);
        // Fix it by hand while armed: the confirming press must not apply again.
        s.store.document.elements[0].h = 200.0;
        assert!(!s.inspect_apply(index));
        assert!(
            s.inspect.message.contains("no longer there"),
            "{}",
            s.inspect.message
        );
        assert_eq!(
            s.store.document.elements[0].h, 200.0,
            "left as fixed by hand"
        );
    }

    #[test]
    fn move_fixes_carry_children_and_points_reroute() {
        let mut doc = Document::default();
        let host = rect_at("host", 100.0, 100.0);
        doc.elements.push(host.clone());
        let mut pin = rect_at("pin1", 110.0, 110.0);
        pin.parent = Some("host".into());
        doc.elements.push(pin);
        let fix = json!({"tool": "revise", "move": [{"ids": ["host"], "by": [30.0, -10.0]}]});
        let touched = apply_fix_to_document(&mut doc, &fix).unwrap();
        assert!(touched.contains(&"pin1".to_string()));
        assert_eq!(doc.elements[0].x, host.x + 30.0);
        assert_eq!(doc.elements[1].x, 140.0);
        let mut line = Element::new("arrow", 200.0, 200.0);
        line.id = "a1".into();
        doc.elements.push(line);
        let fix = json!({"tool": "revise", "replace": [{"id": "a1", "points": [[100.0, 100.0], [300.0, 100.0], [300.0, 300.0]]}]});
        apply_fix_to_document(&mut doc, &fix).unwrap();
        let line = doc.elements.iter().find(|e| e.id == "a1").unwrap();
        assert_eq!(
            (line.x, line.y, line.w, line.h),
            (100.0, 100.0, 200.0, 200.0)
        );
        assert_eq!(line.points.len(), 3);
    }

    #[test]
    fn style_and_distribute_fixes_apply() {
        let mut doc = Document::default();
        for (id, x) in [("a", 0.0), ("b", 100.0), ("c", 400.0)] {
            doc.elements.push(rect_at(id, x, 0.0));
        }
        let fix = json!({"tool": "revise", "style": [{"ids": ["a"], "text_color": "#282839"}]});
        apply_fix_to_document(&mut doc, &fix).unwrap();
        assert_eq!(doc.elements[0].style.text_color.as_deref(), Some("#282839"));
        let fix = json!({"tool": "layout_align", "ids": ["a", "b", "c"], "mode": "distribute_h"});
        apply_fix_to_document(&mut doc, &fix).unwrap();
        let bx = doc.elements[1].x;
        assert!(
            (bx - 200.0).abs() < 0.01,
            "middle box centred at 200, got {bx}"
        );
        let fix = json!({"tool": "revise", "front": ["a"]});
        apply_fix_to_document(&mut doc, &fix).unwrap();
        assert_eq!(doc.elements.last().unwrap().id, "a");
    }

    fn scene_el(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("scene", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 1600.0, 900.0);
        e
    }

    fn box_el(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, w, h);
        e
    }

    #[test]
    fn editor_deck_is_checked_against_scenes_not_a_1200x800_page() {
        let mut s = state();
        s.store.document.elements.push(scene_el("s1", 0.0, 0.0));
        s.store.document.elements.push(scene_el("s2", 1700.0, 0.0));
        s.store
            .document
            .elements
            .push(box_el("bg1", 0.0, 0.0, 1600.0, 900.0));
        s.store
            .document
            .elements
            .push(box_el("a1", 100.0, 120.0, 200.0, 90.0));
        s.store
            .document
            .elements
            .push(box_el("a2", 700.0, 500.0, 200.0, 90.0));
        let mut rel = Element::new("arrow", 0.0, 0.0);
        rel.id = "rel".into();
        (rel.w, rel.h) = (800.0, 470.0);
        rel.points = vec![[300.0, 165.0], [700.0, 545.0]];
        rel.style.route = crate::scene::Route::Elbow;
        s.store.document.elements.push(rel);
        // Bleed past scene 2's edge, and stray content beyond every scene.
        s.store
            .document
            .elements
            .push(box_el("bleed", 3220.0, 300.0, 160.0, 80.0));
        s.store
            .document
            .elements
            .push(box_el("stray", 9000.0, 9000.0, 160.0, 80.0));
        s.run_inspect();
        let report = s.inspect.report.as_ref().unwrap();
        assert_eq!(report.target, InspectTarget::Scenes);
        assert_eq!(report.target.label(), "Checking scenes");
        assert!(
            report.findings.iter().all(|f| f.code != "off_canvas"),
            "no false 1200x800 editor blocker: {:?}",
            report
                .findings
                .iter()
                .filter(|f| f.code == "off_canvas")
                .collect::<Vec<_>>()
        );
        assert!(
            report
                .findings
                .iter()
                .all(|f| !(f.code == "connector_crosses_shape" && f.ids.iter().any(|i| i == "bg1"))),
            "no background crossing: {:?}",
            report
                .findings
                .iter()
                .filter(|f| f.code == "connector_crosses_shape")
                .collect::<Vec<_>>()
        );
        let bleed = report
            .findings
            .iter()
            .find(|f| f.code == "scene_clip" && f.ids == ["bleed"])
            .expect("bleed is reported per scene");
        assert_eq!(bleed.severity, Severity::Info);
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "scene_unassigned" && f.ids.iter().any(|i| i == "stray"))
        );
        // Target, theme and export crop are part of the staleness key.
        assert!(!s.inspect_stale());
        s.dark.set(true);
        assert!(s.inspect_stale(), "theme change stales the report");
        s.dark.set(false);
        assert!(!s.inspect_stale());
        s.export.crop = crate::export::spec::Crop::Page;
        assert_eq!(
            s.editor_inspect_target().label(),
            "Checking page crop 1200\u{d7}800"
        );
        assert!(s.inspect_stale(), "explicit page crop stales the report");
        s.export.crop = crate::export::spec::Crop::Drawing;
        assert!(!s.inspect_stale());
    }

    #[test]
    fn a_bound_arrow_move_that_changes_nothing_drawn_is_not_offered() {
        let mut s = state();
        // Cover first, so the label-overlap fix proposes moving the arrow.
        let mut cover = rect_at("cover", 0.0, 0.0);
        cover.label = Some("Cover label".into());
        s.store.document.elements.push(cover);
        let mut a = rect_at("a", 100.0, 100.0);
        a.label = Some("Alpha".into());
        let mut b = rect_at("b", 620.0, 440.0);
        b.label = Some("Beta".into());
        let mut eval = Element::new("arrow", 0.0, 0.0);
        eval.id = "eval".into();
        (eval.w, eval.h) = (780.0, 540.0);
        eval.points = vec![[260.0, 150.0], [620.0, 490.0]];
        eval.style.route = crate::scene::Route::Elbow;
        eval.label = Some("evaluate".into());
        eval.bindings = Some(crate::scene::Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        s.store.document.elements.push(a);
        s.store.document.elements.push(b);
        s.store.document.elements.push(eval);
        // Put the cover's label exactly over the arrow's drawn label.
        let index = crate::geometry::Index::new(&s.store.document);
        let arrow = s
            .store
            .document
            .elements
            .iter()
            .find(|e| &e.id == "eval")
            .unwrap();
        let path = crate::geometry::arrow_points_with(&index, arrow);
        let total = crate::geometry::path_length(&path);
        let mid = crate::geometry::along(&path, total / 2.0);
        let cover = s
            .store
            .document
            .elements
            .iter_mut()
            .find(|e| &e.id == "cover")
            .unwrap();
        (cover.x, cover.y) = (mid[0] - 80.0, mid[1] - 50.0);
        s.run_inspect();
        let at = s
            .inspect_filtered()
            .iter()
            .position(|f| f.code == "label_overlap" && f.ids == ["cover", "eval"])
            .expect("label collision finding");
        assert!(!s.inspect_apply(at), "first press must not confirm a no-op");
        assert!(s.inspect_preview().is_none(), "no preview is held");
        assert!(
            s.inspect.message.contains("would not change"),
            "advice instead of a misleading confirm: {}",
            s.inspect.message
        );
        assert!(s.inspect_refusal(at).is_some(), "refusal is recorded");
        assert!(!s.inspect_fixable(at), "no confirm action is offered");
        assert!(!s.store.can_undo(), "nothing was committed");
    }

    #[test]
    fn preview_cancel_stale_discard_and_confirm_are_one_undo_step() {
        let mut s = state();
        clipped(&mut s);
        s.run_inspect();
        let index = clipped_index(&s);
        assert!(!s.inspect_apply(index));
        let preview = s.inspect_preview().expect("verified preview held");
        assert_eq!(preview.code, "text_clipped");
        assert_eq!(preview.touched, vec!["tiny".to_string()]);
        let change = preview
            .changes
            .iter()
            .find(|c| c.id == "tiny")
            .expect("actual geometry change recorded");
        assert_eq!(change.before[3], 30.0);
        assert!(change.after[3] > 30.0, "after height {}", change.after[3]);
        assert_eq!(
            s.store.document.elements[0].h, 30.0,
            "preview is non-destructive"
        );
        assert!(s.cancel_inspect_preview());
        assert!(s.inspect_preview().is_none());
        assert!(
            s.inspect.message.contains("discarded"),
            "{}",
            s.inspect.message
        );
        assert_eq!(s.store.document.elements[0].h, 30.0);
        // Rebuild, then change the drawing: confirm must discard as stale.
        assert!(!s.inspect_apply(index));
        assert!(s.inspect_preview().is_some());
        s.store.revision += 1;
        assert!(!s.inspect_apply(index));
        assert!(s.inspect_preview().is_none(), "stale preview discarded");
        assert!(
            s.inspect.message.contains("drawing changed since"),
            "{}",
            s.inspect.message
        );
        assert_eq!(
            s.store.document.elements[0].h, 30.0,
            "stale clone not applied"
        );
        // A fresh preview confirms and undoes in one step.
        assert!(!s.inspect_apply(index));
        assert!(s.inspect_apply(index));
        assert!(s.store.document.elements[0].h > 30.0);
        assert!(s.inspect_preview().is_none());
        assert!(s.store.undo());
        assert_eq!(s.store.document.elements[0].h, 30.0);
    }

    #[test]
    fn a_fix_that_creates_a_new_blocking_problem_is_refused() {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 0.0, 0.0));
        s.store.document.elements.push(rect_at("b", 60.0, 10.0));
        // Exactly where the suggested separation move puts b.
        s.store.document.elements.push(rect_at("c", 60.0, 104.0));
        s.run_inspect();
        let index = s
            .inspect_filtered()
            .iter()
            .position(|f| f.code == "shapes_overlap" && f.ids == ["a", "b"])
            .expect("overlap finding");
        assert!(!s.inspect_apply(index));
        assert!(s.inspect_preview().is_none());
        assert!(
            s.inspect.message.contains("new problem"),
            "refusal names the created problem: {}",
            s.inspect.message
        );
        assert_eq!(s.store.document.elements[1].y, 10.0, "b did not move");
        assert!(!s.store.can_undo());
    }

    #[test]
    fn a_truncated_inspection_does_not_claim_clean() {
        let mut s = state();
        for i in 0..5001 {
            let mut e = Element::new("rect", 0.0, 0.0);
            e.id = format!("r{i}");
            (e.x, e.y, e.w, e.h) = (
                (i % 80) as f32 * 300.0,
                (i / 80) as f32 * 300.0,
                100.0,
                60.0,
            );
            s.store.document.elements.push(e);
        }
        s.run_inspect();
        let report = s.inspect.report.as_ref().unwrap();
        assert!(report.truncated);
        assert!(
            s.inspect.message.contains("not a complete clean bill"),
            "truncated must not claim clean: {}",
            s.inspect.message
        );
    }
}
