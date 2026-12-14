//! Automation: the optional in-editor PsychoScript panel. A script (typed, a text
//! selection, or a recipe with validated parameters) runs once, in the background, on a
//! scoped draft built from the current drawing — the same scope, claim, lock and
//! read-only rules an Ask AI run lives by (see docs/features/scoped.md). The result is
//! shown as a real preview on the canvas; Apply lands that exact proposal as one undo
//! step (the program is never run a second time), Discard throws it away, and a proposal
//! whose touched elements moved since the run is stale and refuses to apply.
//!
//! Two gates, both explicit and neither automatic. Free-form scripts need scripting
//! on in this editor process (CRTALO_SCRIPT=1, the scoped runner's own gate — the
//! same opt-in Ask AI's script tool uses). Recipes (built-in templates and the
//! person's saved ones) run only from the explicit Preview/Run buttons here,
//! through recipes::insert_recipe on a draft whose host cannot read files,
//! generate images or export. No headless service is involved.
//! Opening a drawing, loading a recipe, or opening this panel never runs anything.

use super::{AppState, Modal};
use crate::canvas_api::Scope;
use crate::canvas_api::render::LocalHost;
use crate::canvas_api::scoped_script::{ScopedScriptSession, scoped_draft};
use crate::claims::{Area, Holder};
use crate::recipes::{self, ParamKind, Placement, RecipeDefinition, RecipeError};
use crate::scene::{Document, Patch};
use rune::TextEdit;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::mpsc;

/// Whether the editor shows Automation entry points (the top-right Scripts
/// pill button, the palette's Automation actions, the Settings scripting block
/// and button, the help row, and the Ctrl+Alt+A shortcut). Scripts are an
/// agent-first surface no human asked for, so while this is false every editor
/// entry point is hidden — there is no secret shortcut to the panel — while the
/// panel, engine, recipes and MCP paths stay intact: scripts still run headless
/// and through Ask AI. Set true to re-expose the UI.
pub(crate) const SHOW_AUTOMATION_UI: bool = false;

/// The panel's two pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutomationTab {
    #[default]
    Script,
    Recipes,
}

/// Which part of the drawing a run may touch. Auto mirrors Ask AI (region, else
/// selection, else the whole drawing); the others pin one part explicitly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutomationScope {
    #[default]
    Auto,
    Selection,
    Region,
    Whole,
}

impl AutomationScope {
    pub fn label(self) -> &'static str {
        match self {
            AutomationScope::Auto => "Auto",
            AutomationScope::Selection => "Selected",
            AutomationScope::Region => "Region",
            AutomationScope::Whole => "Whole",
        }
    }
}

/// One running background job: its claim and the session from before it ran (restored
/// when the preview is discarded).
pub struct RunningAutomation {
    pub generation: u64,
    pub claim: u64,
    session_before: Option<ScopedScriptSession>,
}

/// A finished run's proposal: a patch drawn against the frozen base, shown on the
/// canvas as a preview and applied unchanged (or discarded) by the panel. The program
/// that made it is never run again.
pub struct AutomationProposal {
    pub base: Document,
    pub base_revision: u64,
    pub scope: Scope,
    pub patch: Patch,
    pub preview: Document,
    pub claim: u64,
    pub label: String,
    session_before: Option<ScopedScriptSession>,
}

impl AutomationProposal {
    /// How many elements the patch adds, changes or removes.
    pub fn changed_count(&self) -> usize {
        self.patch.delete_ids.len() + self.patch.upsert_elements.len()
    }
}

/// What the panel shows and remembers while it is open. Window state only: the script,
/// console, session memory and recipe choice are never saved in the drawing, and the
/// in-memory script session dies with the window (see scoped.md).
pub struct AutomationState {
    pub open: bool,
    pub tab: AutomationTab,
    pub scope: AutomationScope,
    /// The script editor's text.
    pub script: TextEdit,
    script_seeded: bool,
    /// The session library (helpers run before every free script), edited as text and
    /// handed to the session on the next run.
    pub library: TextEdit,
    /// Console lines from runs, oldest first (bounded).
    pub console: Vec<String>,
    /// The last run's returned value, as text.
    pub last_value: Option<String>,
    /// The last run's failure, shown in the panel as well as the status line.
    pub last_error: Option<String>,
    /// The session memory keys the last run left behind.
    pub memory_keys: Vec<String>,
    session: Option<ScopedScriptSession>,
    pub running: Option<RunningAutomation>,
    pub proposal: Option<AutomationProposal>,
    /// Whether the last proposal was applied (its one undo step is on the stack).
    pub applied: bool,
    generation: u64,
    result_rx: Option<mpsc::Receiver<AutomationResult>>,
    /// Recipe gallery: the catalog as last loaded, the search text, and the selection.
    pub recipes: Vec<RecipeDefinition>,
    pub recipe_warnings: Vec<String>,
    pub recipe_search: TextEdit,
    pub selected_recipe: Option<String>,
    pub form: Option<RecipeForm>,
    pub form_errors: Vec<String>,
    /// Title being typed for "save this script as a recipe".
    pub recipe_title: TextEdit,
    /// Where user recipes are kept; None uses the app data folder (tests override it).
    pub recipes_dir: Option<PathBuf>,
}

impl Default for AutomationState {
    fn default() -> Self {
        Self {
            open: false,
            tab: AutomationTab::Script,
            scope: AutomationScope::Auto,
            script: TextEdit::new(""),
            script_seeded: false,
            library: TextEdit::new(""),
            console: Vec::new(),
            last_value: None,
            last_error: None,
            memory_keys: Vec::new(),
            session: None,
            running: None,
            proposal: None,
            applied: false,
            generation: 0,
            result_rx: None,
            recipes: Vec::new(),
            recipe_warnings: Vec::new(),
            recipe_search: TextEdit::new(""),
            selected_recipe: None,
            form: None,
            form_errors: Vec::new(),
            recipe_title: TextEdit::new(""),
            recipes_dir: None,
        }
    }
}

/// A first-run example that teaches batching: one canvas.shapes call for every step.
const SEEDED_SCRIPT: &str = "// Batch shapes in one call; console.log reports back.\n\
const slots = layout.row({ count: 3, at: [40, 40], size: [160, 48], gap: 60 });\n\
canvas.shapes({ shapes: slots.map((slot, i) => ({ ...slot, id: 'step' + i, kind: 'rect', label: 'Step ' + (i + 1) })) });\n\
console.log('drew 3 steps');\n";

/// How many console lines the panel keeps.
const MAX_CONSOLE: usize = 200;

/// The area, draft selection and confinement region of one run (see automation_area).
type AutomationArea = (Area, Vec<String>, Option<[f32; 4]>);

/// What one kind of automation run does, handed to the background worker.
enum AutomationKind {
    Script {
        code: String,
    },
    Recipe {
        def: Box<RecipeDefinition>,
        params: Value,
        placement: Placement,
    },
}

/// A finished worker run, delivered to the UI thread's poll. Contains the proposal (if
/// the run succeeded and changed something), never a second runnable program.
struct AutomationResult {
    generation: u64,
    label: String,
    ok: bool,
    kept: bool,
    logs: Vec<String>,
    value: Option<Value>,
    error: Option<String>,
    engine: Option<String>,
    calls: Option<u64>,
    patch: Option<Patch>,
    preview: Option<Document>,
    base: Document,
    base_revision: u64,
    scope: Scope,
    session_after: Option<ScopedScriptSession>,
}

/// Everything the background worker needs to run one program against one scoped draft.
struct AutomationJob {
    generation: u64,
    label: String,
    kind: AutomationKind,
    base: Document,
    base_revision: u64,
    selection: Vec<String>,
    region: Option<[f32; 4]>,
    brief: String,
    assets_dir: PathBuf,
    session: Option<ScopedScriptSession>,
}

/// Runs one program on a scoped draft, off the UI thread. Script runs go through the
/// scoped session (its rollback, file/generation refusal and in-memory state apply);
/// recipe runs resolve the validated parameters to code and insert it once through
/// recipes::insert_recipe on the same scoped draft with a files-off host. Either way
/// the draft's scope, locks and region check every inner call, a failed run rolls the
/// draft back whole, and only the resulting patch and preview document come back.
fn run_automation_job(job: AutomationJob) -> AutomationResult {
    let AutomationJob {
        generation,
        label,
        kind,
        base,
        base_revision,
        selection,
        region,
        brief,
        assets_dir,
        session,
    } = job;
    let mut draft = scoped_draft(base.clone(), base_revision, &selection, &[], region);
    draft.brief = brief;
    draft.assets = vec![assets_dir.clone()];
    let scope = draft.scope.clone();
    // Files off, generation off: a script (or recipe) can only use image bytes, assets
    // already in the drawing, and saved stamps.
    let mut host = LocalHost::new(assets_dir.clone(), assets_dir.clone(), &draft.assets);
    let mut session = session;
    let (ok, kept, logs, value, error, engine, calls) = match &kind {
        AutomationKind::Script { code } => {
            let session = session.get_or_insert_with(ScopedScriptSession::default);
            let result = session.run(
                &mut draft,
                &json!({ "code": code, "revision": base_revision }),
                &mut host,
            );
            let body = &result.value;
            let logs = body
                .get("logs")
                .and_then(Value::as_array)
                .map(|lines| {
                    lines
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let error = if result.error {
                Some(error_text(
                    body.get("error").cloned().unwrap_or(Value::Null),
                ))
            } else {
                None
            };
            (
                !result.error,
                body.get("kept") == Some(&Value::Bool(true)),
                logs,
                if result.error {
                    None
                } else {
                    body.get("value").cloned()
                },
                error,
                body.get("engine")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                body.get("calls").and_then(Value::as_u64),
            )
        }
        AutomationKind::Recipe {
            def,
            params,
            placement,
        } => match recipes::insert_recipe(&mut draft, def, params, placement.clone(), &mut host) {
            Ok(run) => (
                run.ok,
                false,
                Vec::new(),
                None,
                if run.ok { None } else { run.error },
                Some(run.engine),
                None,
            ),
            Err(problem) => (
                false,
                false,
                Vec::new(),
                None,
                Some(problem.to_string()),
                None,
                None,
            ),
        },
    };
    let patch = if ok || kept {
        draft.patch("Automation preview")
    } else {
        None
    };
    let preview = patch.as_ref().map(|_| draft.document.as_ref().clone());
    AutomationResult {
        generation,
        label,
        ok,
        kept,
        logs,
        value,
        error,
        engine,
        calls,
        patch,
        preview,
        base,
        base_revision,
        scope,
        session_after: session,
    }
}

/// A script failure as one line: the message, with its line/column when the engine gave one.
fn error_text(error: Value) -> String {
    match error {
        Value::String(text) => text,
        Value::Object(map) => {
            let message = map
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("the script failed");
            match map.get("location") {
                Some(Value::Object(loc)) => {
                    let line = loc.get("line").and_then(Value::as_u64).unwrap_or(0);
                    let column = loc.get("column").and_then(Value::as_u64).unwrap_or(0);
                    if line > 0 {
                        format!("{message} (line {line}, column {column})")
                    } else {
                        message.to_owned()
                    }
                }
                _ => message.to_owned(),
            }
        }
        other => other.to_string(),
    }
}

/// The ordinary (non-ERD) tables in a document, by id, in drawing order.
pub fn ordinary_table_ids(document: &Document) -> Vec<String> {
    document
        .elements
        .iter()
        .filter(|e| e.kind == "table" && e.table.as_ref().is_some_and(|t| t.row_ids.is_empty()))
        .map(|e| e.id.clone())
        .collect()
}

/// The table a linked chart should use: the selected ordinary table if there is one,
/// else the document's only ordinary table.
pub fn linked_table_choice(document: &Document, selected: &[String]) -> Option<String> {
    let tables = ordinary_table_ids(document);
    if let Some(id) = selected.iter().find(|id| tables.contains(id)) {
        return Some(id.clone());
    }
    match tables.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

/// Why a proposal may no longer be applied, if it may not: the drawing moved on in a
/// way the patch touches. Unrelated edits elsewhere rebase cleanly, exactly as an AI
/// run's finish does; a changed touched element (or changed drawing meta) is stale.
pub fn proposal_stale_reason(
    current: &Document,
    current_revision: u64,
    proposal: &AutomationProposal,
) -> Option<String> {
    if current_revision == proposal.base_revision {
        return None;
    }
    let stale = |what: &str| {
        Some(format!(
            "The drawing changed since this preview was made (revision {} → {current_revision}: {what}). Discard it and run again.",
            proposal.base_revision
        ))
    };
    if current.meta != proposal.base.meta {
        return stale("its title or paper changed");
    }
    fn by_id<'a>(doc: &'a Document, id: &str) -> Option<&'a crate::scene::Element> {
        doc.elements.iter().find(|e| e.id == id)
    }
    for id in proposal
        .patch
        .delete_ids
        .iter()
        .chain(proposal.patch.upsert_elements.iter().map(|e| &e.id))
    {
        if by_id(current, id) != by_id(&proposal.base, id) {
            return stale(&format!("{id} was edited meanwhile"));
        }
    }
    None
}

/// The dominant fill colours of a recipe's bundled thumbnail SVG, in order: the small
/// colour bars a gallery tile is drawn from (there is no SVG rasteriser in the editor,
/// and a tile must never run the recipe to preview it).
pub fn thumb_colors(svg: &str) -> Vec<String> {
    let mut colors: Vec<String> = Vec::new();
    let bytes = svg.as_bytes();
    let mut at = 0;
    while let Some(pos) = find_subslice(&bytes[at..], b"fill=\"") {
        let start = at + pos + 6;
        let Some(end) = svg[start..].find('"') else {
            break;
        };
        let color = &svg[start..start + end];
        if color.starts_with('#')
            && color.len() == 7
            && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
            && !colors.iter().any(|c| c == color)
        {
            colors.push(color.to_owned());
        }
        at = start + end;
    }
    colors
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

impl AppState {
    /// Opens the Automation panel (closing Ask AI's), seeds the example script once, and
    /// loads the recipe catalog. Opening the panel runs nothing.
    pub fn open_automation_panel(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None || self.presenting() {
            return;
        }
        self.close_ai_panel();
        self.automation.open = true;
        if !self.automation.script_seeded {
            self.automation.script_seeded = true;
            if self.automation.script.text.trim().is_empty() {
                self.automation.script = TextEdit::new(SEEDED_SCRIPT);
            }
        }
        self.automation.script.focused = true;
        self.refresh_recipes();
    }

    /// Opens the Automation panel on its Recipes page (for the palette's later entry).
    pub fn open_automation_recipes(&mut self) {
        self.open_automation_panel();
        self.automation.tab = AutomationTab::Recipes;
        self.automation.script.focused = false;
        self.automation.recipe_search.focused = true;
    }

    pub fn close_automation_panel(&mut self) {
        self.automation.open = false;
        self.automation.script.focused = false;
        self.automation.library.focused = false;
        self.automation.recipe_search.focused = false;
        self.automation.recipe_title.focused = false;
    }

    /// Toggles the Automation panel, like Ctrl+Alt+A and the Scripts chrome button.
    pub fn toggle_automation_panel(&mut self) {
        if self.automation.open {
            self.close_automation_panel();
        } else {
            self.open_automation_panel();
        }
    }

    /// Whether an Automation text field has the keyboard (so Space types, not pans).
    pub fn automation_text_focused(&self) -> bool {
        let a = &self.automation;
        a.script.focused
            || a.library.focused
            || a.recipe_search.focused
            || a.recipe_title.focused
            || a.form.as_ref().is_some_and(|form| {
                form.values.iter().any(|v| match v {
                    ParamState::Text(t) => t.focused,
                    ParamState::List(items) => items.iter().any(|t| t.focused),
                    ParamState::Objects(items) => items
                        .iter()
                        .flat_map(|item| item.iter())
                        .any(|f| matches!(f, FieldState::Text(t) if t.focused)),
                    _ => false,
                })
            })
    }

    /// The area, selection and region a run under the chosen scope may touch.
    fn automation_area(&self, choice: AutomationScope) -> Result<AutomationArea, String> {
        let doc = &self.store.document;
        match choice {
            AutomationScope::Auto => {
                let area = self.area_for_ai();
                let region = area.rect();
                Ok((area.clone(), self.selection_for_area(&area), region))
            }
            AutomationScope::Selection => {
                let free: Vec<String> = self
                    .selected
                    .iter()
                    .filter(|id| self.claims.blocking_ids(std::slice::from_ref(id)).is_none())
                    .cloned()
                    .collect();
                if free.is_empty() {
                    return Err(
                        "Nothing selected that is free to change. Select something first, or choose the Whole scope."
                            .into(),
                    );
                }
                let area = crate::claims::padded_selection(doc, &free)
                    .ok_or_else(|| "The selection is no longer on the drawing.".to_owned())?;
                let region = area.rect();
                Ok((area.clone(), self.selection_for_area(&area), region))
            }
            AutomationScope::Region => {
                let rect = self.region_for_ai().ok_or_else(|| {
                    "No marked region. Drag one with the Region tool first, or choose another scope."
                        .to_owned()
                })?;
                let area = Area::Region(rect);
                Ok((area.clone(), self.selection_for_area(&area), Some(rect)))
            }
            AutomationScope::Whole => Ok((Area::Whole, Vec::new(), None)),
        }
    }

    /// The selection an AI-style request over an area carries, frozen now (see jobs.rs).
    fn selection_for_area(&self, area: &Area) -> Vec<String> {
        let doc = &self.store.document;
        match area {
            Area::Whole => Vec::new(),
            Area::Region(_) | Area::Scene { .. } => {
                let mut ids: Vec<String> =
                    crate::claims::owned_ids(doc, area).into_iter().collect();
                ids.sort();
                ids
            }
            Area::Elements { ids, .. } => ids
                .iter()
                .filter(|id| doc.elements.iter().any(|e| &e.id == *id))
                .cloned()
                .collect(),
        }
    }

    fn automation_console(&mut self, line: impl Into<String>) {
        self.automation.console.push(line.into());
        let extra = self.automation.console.len().saturating_sub(MAX_CONSOLE);
        if extra > 0 {
            self.automation.console.drain(..extra);
        }
    }

    fn automation_fail(&mut self, message: String) {
        self.automation.last_error = Some(message.clone());
        self.automation_console(format!("Error: {message}"));
        self.error = Some(message);
    }

    /// Whether free-form scripts may run in this editor process (the scoped opt-in).
    pub fn automation_scripting_on(&self) -> bool {
        crate::canvas_api::scoped_script::enabled()
    }

    /// Runs the whole script editor text. Explicit only: the Run button, or Ctrl+Enter
    /// in the editor. Refused (with the reason in the console) while scripting is off in
    /// this editor process.
    pub fn run_automation_script(&mut self) {
        let code = self.automation.script.text.clone();
        self.start_script_run(code, "Automation script");
    }

    /// Runs only the text selected in the script editor. With no selection it says so
    /// instead of running everything.
    pub fn run_automation_selection(&mut self) {
        let (lo, hi) = self.automation.script.range();
        if lo == hi {
            self.automation_fail(
                "Select the script text to run first (drag in the editor), or use Run for the whole script."
                    .into(),
            );
            return;
        }
        let code = self.automation.script.text[lo..hi].to_owned();
        self.start_script_run(code, "Automation selection");
    }

    fn start_script_run(&mut self, code: String, label: &str) {
        if code.trim().is_empty() {
            self.automation_fail("The script is empty.".into());
            return;
        }
        if !self.automation_scripting_on() {
            self.automation_fail(
                "Free scripts are off in this editor process. Relaunch Crtalo with CRTALO_SCRIPT=1 to turn them on (built-in and saved recipes below still run by Preview, no service needed)."
                    .into(),
            );
            return;
        }
        let brief: String = code.chars().take(400).collect();
        self.begin_run(AutomationKind::Script { code }, label, brief);
    }

    /// Validates the recipe form and runs its Preview: one background run on a scoped
    /// draft, shown on the canvas for Apply/Discard. Validation problems stay in the
    /// form; a run failure is reported in the console and rolls back whole.
    pub fn run_automation_recipe(&mut self) {
        let Some(def) = self.automation.selected_recipe_def() else {
            self.automation_fail("Choose a recipe first.".into());
            return;
        };
        let Some(mut params) = self.automation_recipe_params(&def) else {
            return;
        };
        if def.id == "selected-table-to-linked-chart" {
            match self.pin_linked_table(&params) {
                Ok(pinned) => params = pinned,
                Err(problem) => {
                    self.automation.form_errors = vec![problem];
                    return;
                }
            }
        }
        self.automation.form_errors.clear();
        let placement = self.recipe_placement();
        let label = def.title.clone();
        let brief = format!("Recipe: {}", def.title);
        self.begin_run(
            AutomationKind::Recipe {
                def: Box::new(def),
                params,
                placement,
            },
            &label,
            brief,
        );
    }

    /// The selected recipe's validated parameters, or None with form_errors filled.
    fn automation_recipe_params(&mut self, def: &RecipeDefinition) -> Option<Value> {
        let Some(form) = &self.automation.form else {
            return Some(def.defaults());
        };
        let value = form.to_value(def);
        match recipes::validate_params(def, &value) {
            Ok(normalized) => {
                self.automation.form_errors.clear();
                Some(normalized)
            }
            Err(RecipeError::Invalid(problems)) => {
                self.automation.form_errors = problems;
                None
            }
            Err(other) => {
                self.automation.form_errors = vec![other.to_string()];
                None
            }
        }
    }

    /// Pins the linked-chart table_id from the parameter, the selected ordinary
    /// table, or the document's only one — checked against the real table.
    fn pin_linked_table(&self, params: &Value) -> Result<Value, String> {
        let chart_type = params
            .get("chart_type")
            .and_then(Value::as_str)
            .unwrap_or("bar")
            .to_owned();
        let title = params
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let given = params
            .get("table_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let table_id = if given.is_empty() {
            linked_table_choice(&self.store.document, &self.selected).ok_or_else(|| {
                let tables = ordinary_table_ids(&self.store.document);
                if tables.is_empty() {
                    "No ordinary table in this drawing. Insert a table first, then preview the chart beside it."
                        .to_owned()
                } else {
                    format!(
                        "Several tables here ({}); select the one to chart, or type its id.",
                        tables.join(", ")
                    )
                }
            })?
        } else {
            given
        };
        let pinned =
            recipes::table_chart_params(&self.store.document, &table_id, &chart_type, &title)
                .map_err(|e| e.to_string())?;
        let mut map = params.as_object().cloned().unwrap_or_default();
        if let Some(id) = pinned.get("table_id") {
            map.insert("table_id".into(), id.clone());
        }
        Ok(Value::Object(map))
    }

    /// Where a recipe's top-left corner goes: the selection's corner, else the marked
    /// region's, else where the pointer rests.
    pub fn recipe_placement(&self) -> Placement {
        let at = if let Some(bounds) = self.selection_world_bounds() {
            [bounds[0], bounds[1]]
        } else if let Some(region) = self.region {
            [region[0], region[1]]
        } else {
            self.cursor_world()
        };
        Placement::at(at[0] as f64, at[1] as f64)
    }

    /// Shared run start: guards, scope + claim, session handover. On success the
    /// running job is recorded and its AutomationJob returned; the claim stays held
    /// until Apply, Discard, failure, or a no-change success releases it.
    fn prepare_run(
        &mut self,
        kind: AutomationKind,
        label: &str,
        brief: String,
    ) -> Option<AutomationJob> {
        if self.automation.running.is_some() {
            self.automation_fail("A run is already going; wait for it or cancel it.".into());
            return None;
        }
        if self.gesture.is_some() || self.presenting() {
            self.automation_fail("Finish the canvas edit first.".into());
            return None;
        }
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            self.automation_fail(message);
            return None;
        }
        if self.versions.preview.is_some() {
            self.automation_fail("Close the version preview to run a script.".into());
            return None;
        }
        // A fresh run supersedes an unapplied preview: discard it (releasing its claim
        // and restoring the session from before it) rather than stacking proposals.
        if self.automation.proposal.is_some() {
            self.discard_automation_proposal();
        }
        self.automation.applied = false;
        self.automation.last_error = None;
        self.automation.last_value = None;
        let (area, selection, region) = match self.automation_area(self.automation.scope) {
            Ok(resolved) => resolved,
            Err(problem) => {
                self.automation_fail(problem);
                return None;
            }
        };
        let claim_label = format!("Automation: {label}");
        let claim = match self.claims.request(
            &self.store.document,
            Holder::Run {
                session: format!("automation-{label}"),
            },
            area,
            &claim_label,
            false,
        ) {
            Ok(claim) => claim,
            Err(busy) => {
                let labels: Vec<String> = busy
                    .blocking
                    .iter()
                    .filter_map(|id| self.claims.get(*id))
                    .map(|c| c.label.clone())
                    .collect();
                self.automation_fail(format!(
                    "This part of the drawing is busy ({}) working there. Wait for it, or choose another scope.",
                    labels.join(", ")
                ));
                return None;
            }
        };
        // Hand the script session to the worker, keeping a copy to restore on discard.
        let session_before = self.automation.session.clone();
        let job_session = match &kind {
            AutomationKind::Script { .. } => {
                let mut session = self.automation.session.take().unwrap_or_default();
                let library = self.automation.library.text.clone();
                if library != session.library()
                    && let Err(problem) = session.set_library(library)
                {
                    self.automation.session = session_before.clone();
                    self.release_automation_claim(claim);
                    self.automation_fail(problem);
                    return None;
                }
                Some(session)
            }
            AutomationKind::Recipe { .. } => None,
        };
        self.automation.generation += 1;
        let generation = self.automation.generation;
        self.automation.running = Some(RunningAutomation {
            generation,
            claim,
            session_before,
        });
        self.automation_console(format!("Running {label}…"));
        self.status = format!("Automation running: {label}");
        Some(AutomationJob {
            generation,
            label: label.to_owned(),
            kind,
            base: self.store.document.clone(),
            base_revision: self.store.revision,
            selection,
            region,
            brief,
            assets_dir: self.assets.folder().to_path_buf(),
            session: job_session,
        })
    }

    /// Starts a run in the background (the UI thread never waits on the engine).
    fn begin_run(&mut self, kind: AutomationKind, label: &str, brief: String) -> bool {
        match self.prepare_run(kind, label, brief) {
            Some(job) => self.spawn_automation_job(job),
            None => false,
        }
    }

    /// Sends a built job to the background worker; on spawn failure the run is cleaned up.
    fn spawn_automation_job(&mut self, job: AutomationJob) -> bool {
        let (tx, rx) = mpsc::channel();
        self.automation.result_rx = Some(rx);
        let waker = self.waker.clone();
        let spawned = std::thread::Builder::new()
            .name("crtalo-automation".into())
            .spawn(move || {
                let result = run_automation_job(job);
                let _ = tx.send(result);
                crate::ai::wake(&waker);
            });
        match spawned {
            Ok(_) => true,
            Err(problem) => {
                if let Some(running) = self.automation.running.take() {
                    self.release_automation_claim(running.claim);
                    self.automation.session = running.session_before;
                }
                self.automation_fail(format!("Could not start the script worker: {problem}"));
                false
            }
        }
    }

    /// Releases an automation claim and starts any AI job it was holding back.
    fn release_automation_claim(&mut self, claim: u64) {
        let promoted = self.claims.release(claim);
        for next in promoted {
            self.start_job(next);
        }
    }

    /// Drains finished worker results. Called from the window poll; returns whether the
    /// panel changed.
    pub(super) fn poll_automation(&mut self) -> bool {
        let mut changed = false;
        loop {
            let next = match &self.automation.result_rx {
                Some(rx) => rx.try_recv(),
                None => return changed,
            };
            match next {
                Ok(result) => {
                    changed = true;
                    self.install_automation_result(result);
                }
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.automation.result_rx = None;
                    return changed;
                }
            }
        }
    }

    /// Installs one worker result: console and session always; a proposal (with its
    /// real canvas preview) on success with changes; a reported failure otherwise.
    fn install_automation_result(&mut self, result: AutomationResult) {
        let Some(running) = self.automation.running.take() else {
            return;
        };
        if result.generation != running.generation {
            // A superseded run (cancelled or replaced while it ran): its claim was
            // already released and its session restored; drop the result whole.
            self.automation.running = Some(running);
            return;
        }
        if let Some(session) = result.session_after {
            self.automation.session = Some(session);
        }
        self.automation.memory_keys = self
            .automation
            .session
            .as_ref()
            .map(|s| {
                let mut keys = s.memory_keys();
                keys.sort();
                keys
            })
            .unwrap_or_default();
        for line in &result.logs {
            self.automation_console(line.clone());
        }
        if let Some(value) = &result.value
            && !value.is_null()
        {
            self.automation.last_value = Some(value.to_string());
            self.automation_console(format!("→ {value}"));
        }
        let engine_note = result
            .engine
            .as_deref()
            .map(|engine| format!(" ({engine} engine)"))
            .unwrap_or_default();
        let calls_note = result
            .calls
            .map(|n| format!(" · {n} calls"))
            .unwrap_or_default();
        if result.ok || result.kept {
            match (result.patch, result.preview) {
                (Some(patch), Some(preview)) => {
                    let count = patch.delete_ids.len() + patch.upsert_elements.len();
                    self.automation_console(format!(
                        "Preview ready{engine_note}: {count} change{} on the canvas{calls_note}, not applied yet.",
                        if count == 1 { "" } else { "s" }
                    ));
                    self.preview_revision = Some(self.store.revision);
                    self.preview = Some(preview.clone());
                    self.automation.proposal = Some(AutomationProposal {
                        base: result.base,
                        base_revision: result.base_revision,
                        scope: result.scope,
                        patch,
                        preview,
                        claim: running.claim,
                        label: result.label.clone(),
                        session_before: running.session_before,
                    });
                    self.status = "Automation preview — Apply it, or Discard it".into();
                }
                _ => {
                    self.release_automation_claim(running.claim);
                    self.automation_console(format!(
                        "Ran{engine_note} with no changes{calls_note}."
                    ));
                    self.status = "Automation ran: no changes".into();
                }
            }
        } else {
            self.release_automation_claim(running.claim);
            let message = result
                .error
                .unwrap_or_else(|| "the script failed".to_owned());
            self.automation_fail(format!("{message}{engine_note}"));
        }
    }

    /// Why the current proposal cannot be applied right now, if it cannot.
    pub fn automation_apply_block(&self) -> Option<String> {
        let proposal = self.automation.proposal.as_ref()?;
        if self.gesture.is_some() {
            return Some("Finish the canvas edit first.".into());
        }
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            return Some(message);
        }
        proposal_stale_reason(&self.store.document, self.store.revision, proposal)
    }

    /// Applies the previewed proposal, unchanged, as one undo step. The program is not
    /// run again: the patch made at Run time is committed (rebased when only untouched
    /// parts of the drawing moved meanwhile). A stale proposal is refused and kept for
    /// Discard.
    pub fn apply_automation_proposal(&mut self) {
        if self.automation.proposal.is_none() {
            return;
        }
        if let Some(problem) = self.automation_apply_block() {
            self.automation_fail(problem);
            return;
        }
        let proposal = self.automation.proposal.take().unwrap();
        let before = self.store.document.clone();
        match proposal
            .scope
            .commit_rebased(&mut self.store, &proposal.base, &proposal.patch)
        {
            Ok(changed) => {
                self.release_automation_claim(proposal.claim);
                self.preview = None;
                self.preview_revision = None;
                if changed {
                    self.changes = super::changes::between(&before, &self.store.document);
                    self.queue_save();
                    self.automation.applied = true;
                    self.automation_console("Applied as one step (Ctrl+Z undoes it).");
                    self.status = "Automation applied — one undo step (Ctrl+Z)".into();
                } else {
                    self.automation_console("Applied: no changes.");
                    self.status = "Automation applied: no changes".into();
                }
                self.error = None;
            }
            Err(message) => {
                self.automation.proposal = Some(proposal);
                self.automation_fail(message);
            }
        }
    }

    /// Undoes an applied automation proposal in its one history step.
    pub fn undo_automation_apply(&mut self) {
        if !self.automation.applied {
            return;
        }
        self.undo(false);
        self.automation.applied = false;
    }

    /// Discards the previewed proposal: the canvas preview goes, the claim is released,
    /// and the script session returns to what it was before that run.
    pub fn discard_automation_proposal(&mut self) {
        let Some(proposal) = self.automation.proposal.take() else {
            return;
        };
        self.release_automation_claim(proposal.claim);
        self.automation.session = proposal.session_before;
        self.automation.memory_keys = self
            .automation
            .session
            .as_ref()
            .map(|s| {
                let mut keys = s.memory_keys();
                keys.sort();
                keys
            })
            .unwrap_or_default();
        self.preview = None;
        self.preview_revision = None;
        self.automation_console("Preview discarded.");
        self.status = "Automation preview discarded".into();
    }

    /// Cancels a running job: its claim is released and its late result ignored (the
    /// worker is bounded by the engine's own timeout and owns only its draft copy).
    pub fn cancel_automation_run(&mut self) {
        let Some(running) = self.automation.running.take() else {
            return;
        };
        self.automation.generation += 1;
        self.release_automation_claim(running.claim);
        self.automation.session = running.session_before;
        self.automation_console("Run cancelled; its result will be ignored.");
        self.status = "Automation run cancelled".into();
    }

    /// Clears the panel job's script session (library, memory, TS declarations).
    pub fn clear_automation_session(&mut self) {
        if self.automation.running.is_some() {
            return;
        }
        if let Some(session) = &mut self.automation.session {
            session.forget();
        }
        self.automation.memory_keys.clear();
        self.automation.library = TextEdit::new("");
        self.automation_console("Session cleared.");
    }

    /// Synchronous run path for tests: prepare exactly as a real run, execute the
    /// worker on this thread, and install the result exactly as the poll does.
    #[cfg(test)]
    fn execute_automation_blocking_for_test(
        &mut self,
        kind: AutomationKind,
        label: &str,
        brief: String,
    ) -> bool {
        match self.prepare_run(kind, label, brief) {
            Some(job) => {
                let result = run_automation_job(job);
                self.install_automation_result(result);
                true
            }
            None => false,
        }
    }

    /// Test entry: run the whole editor script now (enabled gate included).
    #[cfg(test)]
    pub(crate) fn run_automation_script_blocking_for_test(&mut self) -> bool {
        let code = self.automation.script.text.clone();
        if code.trim().is_empty() {
            self.automation_fail("The script is empty.".into());
            return false;
        }
        if !self.automation_scripting_on() {
            self.automation_fail(
                "Free scripts are off in this editor process. Relaunch Crtalo with CRTALO_SCRIPT=1 to turn them on (built-in and saved recipes below still run by Preview, no service needed)."
                    .into(),
            );
            return false;
        }
        let brief: String = code.chars().take(400).collect();
        self.execute_automation_blocking_for_test(
            AutomationKind::Script { code },
            "Automation script",
            brief,
        )
    }

    /// Test entry: run the editor's text selection now.
    #[cfg(test)]
    pub(crate) fn run_automation_selection_blocking_for_test(&mut self) -> bool {
        let (lo, hi) = self.automation.script.range();
        if lo == hi {
            self.automation_fail(
                "Select the script text to run first (drag in the editor), or use Run for the whole script."
                    .into(),
            );
            return false;
        }
        let code = self.automation.script.text[lo..hi].to_owned();
        if !self.automation_scripting_on() {
            self.automation_fail(
                "Free scripts are off in this editor process. Relaunch Crtalo with CRTALO_SCRIPT=1 to turn them on (built-in and saved recipes below still run by Preview, no service needed)."
                    .into(),
            );
            return false;
        }
        let brief: String = code.chars().take(400).collect();
        self.execute_automation_blocking_for_test(
            AutomationKind::Script { code },
            "Automation selection",
            brief,
        )
    }

    /// Test entry: preview the selected recipe now (validation included).
    #[cfg(test)]
    pub(crate) fn run_automation_recipe_blocking_for_test(&mut self) -> bool {
        let Some(def) = self.automation.selected_recipe_def() else {
            self.automation_fail("Choose a recipe first.".into());
            return false;
        };
        let Some(mut params) = self.automation_recipe_params(&def) else {
            return false;
        };
        if def.id == "selected-table-to-linked-chart" {
            match self.pin_linked_table(&params) {
                Ok(pinned) => params = pinned,
                Err(problem) => {
                    self.automation.form_errors = vec![problem];
                    return false;
                }
            }
        }
        self.automation.form_errors.clear();
        let placement = self.recipe_placement();
        let label = def.title.clone();
        let brief = format!("Recipe: {}", def.title);
        self.execute_automation_blocking_for_test(
            AutomationKind::Recipe {
                def: Box::new(def),
                params,
                placement,
            },
            &label,
            brief,
        )
    }

    // --- Recipes -------------------------------------------------------------

    fn automation_recipes_dir(&self) -> PathBuf {
        self.automation
            .recipes_dir
            .clone()
            .unwrap_or_else(recipes::user_recipes_dir)
    }

    /// Reloads the recipe catalog (built-ins plus the person's saved recipes).
    /// Invalid saved files come back as warnings, never as failures to open.
    pub fn refresh_recipes(&mut self) {
        let dir = self.automation_recipes_dir();
        let (defs, warnings) = recipes::catalog(Some(&dir));
        self.automation.recipes = defs;
        self.automation.recipe_warnings = warnings;
        if let Some(id) = &self.automation.selected_recipe
            && !self.automation.recipes.iter().any(|d| &d.id == id)
        {
            self.automation.selected_recipe = None;
            self.automation.form = None;
        }
    }

    /// Recipe ids the gallery search shows, in catalog order.
    pub fn visible_recipe_ids(&self) -> Vec<String> {
        let query = self.automation.recipe_search.text.trim().to_lowercase();
        self.automation
            .recipes
            .iter()
            .filter(|def| {
                query.is_empty()
                    || def.title.to_lowercase().contains(&query)
                    || def.category.to_lowercase().contains(&query)
                    || def.description.to_lowercase().contains(&query)
                    || def.id.to_lowercase().contains(&query)
            })
            .map(|def| def.id.clone())
            .collect()
    }

    /// Selects a recipe for its parameter form, seeded from its defaults. For the
    /// linked-chart recipe the table choice is prefilled from the current selection
    /// (or the document's only ordinary table) when there is one.
    pub fn select_recipe(&mut self, id: &str) {
        let Some(def) = self.automation.recipes.iter().find(|d| d.id == id).cloned() else {
            return;
        };
        self.automation.selected_recipe = Some(id.to_owned());
        self.automation.form = Some(RecipeForm::from_def(&def));
        self.automation.form_errors.clear();
        if def.id == "selected-table-to-linked-chart" {
            self.prefill_linked_table();
        }
    }

    /// Fills the linked-chart form's table_id from the selection/one-table rule, or
    /// records why it cannot (shown in the form; the recipe stays selectable).
    pub fn prefill_linked_table(&mut self) {
        let Some(def) = self.automation.selected_recipe_def() else {
            return;
        };
        if def.id != "selected-table-to-linked-chart" {
            return;
        }
        match linked_table_choice(&self.store.document, &self.selected) {
            Some(table_id) => {
                let chart_type = self
                    .automation
                    .form
                    .as_ref()
                    .and_then(|f| f.get_text(&def, "chart_type"))
                    .filter(|v| matches!(v.as_str(), "bar" | "line" | "area" | "donut"))
                    .unwrap_or_else(|| "bar".into());
                match recipes::table_chart_params(&self.store.document, &table_id, &chart_type, "")
                {
                    Ok(params) => {
                        let title = params
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        if let Some(form) = &mut self.automation.form {
                            form.set_text(&def, "table_id", &table_id);
                            form.set_text(&def, "title", &title);
                        }
                        self.automation.form_errors.clear();
                    }
                    Err(problem) => {
                        self.automation.form_errors = vec![problem.to_string()];
                    }
                }
            }
            None => {
                let tables = ordinary_table_ids(&self.store.document);
                self.automation.form_errors = vec![if tables.is_empty() {
                    "No ordinary table in this drawing yet; insert a table, then it can be charted here."
                        .into()
                } else {
                    format!(
                        "Several tables here ({}); select the one to chart.",
                        tables.join(", ")
                    )
                }];
            }
        }
    }

    /// Loads the selected recipe's resolved code (at its current form values, or its
    /// defaults when they do not validate) into the script editor. Loads never run it.
    pub fn load_selected_recipe_into_editor(&mut self) {
        let Some(def) = self.automation.selected_recipe_def() else {
            self.automation_fail("Choose a recipe first.".into());
            return;
        };
        let params = self
            .automation_recipe_params(&def)
            .unwrap_or_else(|| def.defaults());
        match recipes::resolve(&def, &params, Placement::at(0.0, 0.0)) {
            Ok(code) => {
                self.automation.script = TextEdit::new(code);
                self.automation.script_seeded = true;
                self.automation.tab = AutomationTab::Script;
                self.automation.script.focused = true;
                self.automation_console("Loaded recipe code into the editor (not run).");
            }
            Err(problem) => {
                self.automation.form_errors = vec![problem.to_string()];
            }
        }
    }

    /// Saves the script editor's text as a user recipe under the typed title. The
    /// template is the script itself (no parameters); saving never runs it.
    pub fn save_automation_script_as_recipe(&mut self) {
        let title = self.automation.recipe_title.text.trim().to_owned();
        if title.is_empty() {
            self.automation_fail("Type a title for the recipe first.".into());
            return;
        }
        let template = self.automation.script.text.clone();
        if template.trim().is_empty() {
            self.automation_fail("The script editor is empty; nothing to save.".into());
            return;
        }
        let def = RecipeDefinition {
            id: recipes::slug_of_title(&title),
            title: title.clone(),
            category: "Mine".into(),
            description: "Saved from the Automation panel script editor.".into(),
            source: recipes::RecipeSource::User,
            // The recipe format requires at least one parameter; a saved script reads
            // none of them, so its one parameter is an optional note for the picker.
            params: vec![crate::recipes::ParamDef {
                name: "note".into(),
                label: "Note".into(),
                kind: ParamKind::Text,
                default: serde_json::Value::String(String::new()),
                required: false,
                help: "Optional note saved with this recipe; the script itself does not read it."
                    .into(),
                options: Vec::new(),
                min: None,
                max: None,
                max_length: None,
                max_items: None,
                item_fields: Vec::new(),
            }],
            template,
            thumbnail_svg: None,
            program: false,
        };
        let dir = self.automation_recipes_dir();
        match recipes::save_user_recipe(&dir, &def) {
            Ok(id) => {
                self.refresh_recipes();
                self.select_recipe(&id);
                self.automation_console(format!("Saved recipe “{title}”."));
                self.status = format!("Saved recipe {title}");
            }
            Err(problem) => {
                self.automation_fail(format!("Could not save the recipe: {problem}"));
            }
        }
    }

    /// Deletes the selected user recipe (built-ins cannot be deleted).
    pub fn delete_selected_recipe(&mut self) {
        let Some(def) = self.automation.selected_recipe_def() else {
            return;
        };
        if def.source != recipes::RecipeSource::User {
            self.automation_fail("Built-in recipes cannot be deleted.".into());
            return;
        }
        let id = def.id.clone();
        let dir = self.automation_recipes_dir();
        match recipes::delete_user_recipe(&dir, &id) {
            Ok(()) => {
                self.automation.selected_recipe = None;
                self.automation.form = None;
                self.refresh_recipes();
                self.automation_console(format!("Deleted recipe {}.", def.title));
                self.status = "Recipe deleted".into();
            }
            Err(problem) => {
                self.automation_fail(format!("Could not delete the recipe: {problem}"));
            }
        }
    }

    // --- Recipe form mutations (called by the panel's controls) ----------------

    pub fn toggle_recipe_bool(&mut self, param: usize) {
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::Bool(on)) = form.values.get_mut(param)
        {
            *on = !*on;
        }
    }

    pub fn set_recipe_choice(&mut self, param: usize, value: String) {
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::Choice(choice)) = form.values.get_mut(param)
        {
            *choice = value;
        }
    }

    pub fn add_recipe_list_item(&mut self, param: usize) {
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::List(items)) = form.values.get_mut(param)
        {
            items.push(TextEdit::new(""));
        }
    }

    pub fn remove_recipe_list_item(&mut self, param: usize, item: usize) {
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::List(items)) = form.values.get_mut(param)
            && item < items.len()
        {
            items.remove(item);
        }
    }

    pub fn add_recipe_object_item(&mut self, param: usize) {
        let Some(def) = self.automation.selected_recipe_def() else {
            return;
        };
        let Some(param_def) = def.params.get(param).cloned() else {
            return;
        };
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::Objects(items)) = form.values.get_mut(param)
        {
            items.push(default_object_item(&param_def));
        }
    }

    pub fn remove_recipe_object_item(&mut self, param: usize, item: usize) {
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::Objects(items)) = form.values.get_mut(param)
            && item < items.len()
        {
            items.remove(item);
        }
    }

    /// The mutable text field behind a form control (for the panel's on_edit wiring).
    pub fn recipe_text_mut(&mut self, param: usize) -> &mut TextEdit {
        match &mut self.automation.form.as_mut().expect("recipe form").values[param] {
            ParamState::Text(text) => text,
            other => panic!("recipe param {param} is not a text field: {other:?}"),
        }
    }

    pub fn recipe_list_text_mut(&mut self, param: usize, item: usize) -> &mut TextEdit {
        match &mut self.automation.form.as_mut().expect("recipe form").values[param] {
            ParamState::List(items) => &mut items[item],
            other => panic!("recipe param {param} is not a list field: {other:?}"),
        }
    }

    pub fn toggle_recipe_object_bool(&mut self, param: usize, item: usize, field: usize) {
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::Objects(items)) = form.values.get_mut(param)
            && let Some(FieldState::Bool(on)) = items.get_mut(item).and_then(|i| i.get_mut(field))
        {
            *on = !*on;
        }
    }

    pub fn set_recipe_object_choice(
        &mut self,
        param: usize,
        item: usize,
        field: usize,
        value: String,
    ) {
        if let Some(form) = &mut self.automation.form
            && let Some(ParamState::Objects(items)) = form.values.get_mut(param)
            && let Some(FieldState::Choice(choice)) =
                items.get_mut(item).and_then(|i| i.get_mut(field))
        {
            *choice = value;
        }
    }

    pub fn recipe_object_text_mut(
        &mut self,
        param: usize,
        item: usize,
        field: usize,
    ) -> &mut TextEdit {
        match &mut self.automation.form.as_mut().expect("recipe form").values[param] {
            ParamState::Objects(items) => match &mut items[item][field] {
                FieldState::Text(text) => text,
                other => panic!("recipe object field is not a text field: {other:?}"),
            },
            other => panic!("recipe param {param} is not an object list: {other:?}"),
        }
    }
}

impl AutomationState {
    /// The selected recipe definition, if the catalog still holds it.
    pub fn selected_recipe_def(&self) -> Option<RecipeDefinition> {
        let id = self.selected_recipe.as_ref()?;
        self.recipes.iter().find(|d| &d.id == id).cloned()
    }
}

/// One parameter's editing state in the recipe form.
#[derive(Debug)]
pub enum ParamState {
    Text(Box<TextEdit>),
    Bool(bool),
    Choice(String),
    List(Vec<TextEdit>),
    Objects(Vec<Vec<FieldState>>),
}

/// One object-list item field's editing state.
#[derive(Debug)]
pub enum FieldState {
    Text(Box<TextEdit>),
    Bool(bool),
    Choice(String),
}

/// The parameter form for one recipe: one state per parameter, seeded from defaults
/// and converted back to a validated JSON parameter object on Preview.
#[derive(Debug)]
pub struct RecipeForm {
    pub recipe_id: String,
    pub values: Vec<ParamState>,
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn field_state_from(kind: ParamKind, default: &Value) -> FieldState {
    match kind {
        ParamKind::Boolean => FieldState::Bool(default.as_bool().unwrap_or(false)),
        ParamKind::Select => FieldState::Choice(text_of(default)),
        _ => FieldState::Text(Box::new(TextEdit::new(text_of(default)))),
    }
}

fn default_object_item(param: &crate::recipes::ParamDef) -> Vec<FieldState> {
    param
        .item_fields
        .iter()
        .map(|field| field_state_from(field.kind, &field.default))
        .collect()
}

fn field_value(kind: ParamKind, state: &FieldState) -> Value {
    match state {
        FieldState::Bool(on) => json!(on),
        FieldState::Choice(choice) => json!(choice),
        FieldState::Text(text) => scalar_value(kind, &text.text),
    }
}

/// A numeric field's JSON value: the parsed number, or the raw text when it does not
/// parse (so validate_params reports the field's own problem, not a silent coercion).
fn scalar_value(kind: ParamKind, text: &str) -> Value {
    match kind {
        ParamKind::Number => text
            .trim()
            .parse::<f64>()
            .map(|n| json!(n))
            .unwrap_or_else(|_| json!(text)),
        ParamKind::Integer => match text.trim().parse::<i64>() {
            Ok(n) => json!(n),
            Err(_) => match text.trim().parse::<f64>() {
                Ok(n) if n.fract() == 0.0 => json!(n as i64),
                _ => json!(text),
            },
        },
        _ => json!(text),
    }
}

impl RecipeForm {
    /// A form seeded from the recipe's defaults.
    pub fn from_def(def: &RecipeDefinition) -> Self {
        let defaults = def.defaults();
        let values = def
            .params
            .iter()
            .map(|param| {
                let default = defaults
                    .as_object()
                    .and_then(|map| map.get(&param.name))
                    .cloned()
                    .unwrap_or(Value::Null);
                match param.kind {
                    ParamKind::Boolean => ParamState::Bool(default.as_bool().unwrap_or(false)),
                    ParamKind::Select => ParamState::Choice(text_of(&default)),
                    ParamKind::StringList => ParamState::List(
                        default
                            .as_array()
                            .map(|items| items.iter().map(|i| TextEdit::new(text_of(i))).collect())
                            .unwrap_or_default(),
                    ),
                    ParamKind::ObjectList => ParamState::Objects(
                        default
                            .as_array()
                            .map(|items| {
                                items
                                    .iter()
                                    .map(|item| {
                                        param
                                            .item_fields
                                            .iter()
                                            .map(|field| {
                                                let value = item
                                                    .as_object()
                                                    .and_then(|map| map.get(&field.name))
                                                    .cloned()
                                                    .unwrap_or_else(|| field.default.clone());
                                                field_state_from(field.kind, &value)
                                            })
                                            .collect()
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    ),
                    _ => ParamState::Text(Box::new(TextEdit::new(text_of(&default)))),
                }
            })
            .collect();
        Self {
            recipe_id: def.id.clone(),
            values,
        }
    }

    /// The JSON parameter object the form currently holds (unvalidated).
    pub fn to_value(&self, def: &RecipeDefinition) -> Value {
        let mut map = Map::new();
        for (param, state) in def.params.iter().zip(self.values.iter()) {
            let value = match (param.kind, state) {
                (ParamKind::Boolean, ParamState::Bool(on)) => json!(on),
                (ParamKind::Select, ParamState::Choice(choice)) => json!(choice),
                (ParamKind::StringList, ParamState::List(items)) => {
                    json!(items.iter().map(|t| t.text.clone()).collect::<Vec<_>>())
                }
                (ParamKind::ObjectList, ParamState::Objects(items)) => Value::Array(
                    items
                        .iter()
                        .map(|item| {
                            let mut object = Map::new();
                            for (field, field_state) in param.item_fields.iter().zip(item.iter()) {
                                object.insert(
                                    field.name.clone(),
                                    field_value(field.kind, field_state),
                                );
                            }
                            Value::Object(object)
                        })
                        .collect(),
                ),
                (_, ParamState::Text(text)) => scalar_value(param.kind, &text.text),
                (_, ParamState::Bool(on)) => json!(on),
                (_, ParamState::Choice(choice)) => json!(choice),
                (_, ParamState::List(items)) => {
                    json!(items.iter().map(|t| t.text.clone()).collect::<Vec<_>>())
                }
                (_, ParamState::Objects(items)) => Value::Array(
                    items
                        .iter()
                        .map(|item| {
                            let mut object = Map::new();
                            for (field, field_state) in param.item_fields.iter().zip(item.iter()) {
                                object.insert(
                                    field.name.clone(),
                                    field_value(field.kind, field_state),
                                );
                            }
                            Value::Object(object)
                        })
                        .collect(),
                ),
            };
            map.insert(param.name.clone(), value);
        }
        Value::Object(map)
    }

    /// The text/choice value of one named parameter (for prefill checks).
    pub fn get_text(&self, def: &RecipeDefinition, name: &str) -> Option<String> {
        let index = def.params.iter().position(|p| p.name == name)?;
        match self.values.get(index)? {
            ParamState::Text(text) => Some(text.text.clone()),
            ParamState::Choice(choice) => Some(choice.clone()),
            _ => None,
        }
    }

    /// Sets one named text/choice parameter (the linked-chart table prefill).
    pub fn set_text(&mut self, def: &RecipeDefinition, name: &str, text: &str) {
        let Some(index) = def.params.iter().position(|p| p.name == name) else {
            return;
        };
        match self.values.get_mut(index) {
            Some(ParamState::Text(field)) => **field = TextEdit::new(text),
            Some(ParamState::Choice(choice)) => *choice = text.to_owned(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
