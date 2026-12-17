//! The command palette's window state and behaviour: one modal with three modes.
//!
//! Commands mode (Ctrl+Shift+P) searches the action registry. Find mode (Ctrl+F) searches the
//! drawing's text and replaces it, one hit or all at once, as a single undo step. Templates
//! mode inserts a built-in or saved template, or saves the selection as a new template. The
//! view in view/command_palette.rs only draws what this state decides; the registry in
//! action_registry.rs only says what exists. Adding a mode is a variant here, a branch in
//! 'palette_key' and 'execute_selected', and a section in the view.
use super::action_registry::{Action, availability, search};
use super::drawing_search::{SearchHit, SearchOptions, SearchScope};
use super::{AppState, Modal, Tool};
use rune::{Key, KeyEvent, TextEdit, Tx};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The palette's three modes. Tab cycles them, and the palette actions open a chosen one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaletteMode {
    #[default]
    Commands,
    Find,
    Templates,
    Styles,
}

impl PaletteMode {
    pub fn label(self) -> &'static str {
        match self {
            PaletteMode::Commands => "Commands",
            PaletteMode::Find => "Find & replace",
            PaletteMode::Templates => "Templates",
            PaletteMode::Styles => "Styles",
        }
    }

    pub fn next(self) -> PaletteMode {
        match self {
            PaletteMode::Commands => PaletteMode::Find,
            PaletteMode::Find => PaletteMode::Templates,
            PaletteMode::Templates => PaletteMode::Styles,
            PaletteMode::Styles => PaletteMode::Commands,
        }
    }

    pub fn prev(self) -> PaletteMode {
        match self {
            PaletteMode::Commands => PaletteMode::Styles,
            PaletteMode::Find => PaletteMode::Commands,
            PaletteMode::Templates => PaletteMode::Find,
            PaletteMode::Styles => PaletteMode::Templates,
        }
    }

    #[allow(dead_code)]
    pub const ORDER: [PaletteMode; 4] = [
        PaletteMode::Commands,
        PaletteMode::Find,
        PaletteMode::Templates,
        PaletteMode::Styles,
    ];
}

/// One row of the commands list: the action and, when it cannot run now, why.
#[derive(Clone, Debug)]
pub struct PaletteRow {
    pub action: Action,
    pub reason: Option<String>,
}

impl PaletteRow {
    pub fn enabled(&self) -> bool {
        self.reason.is_none()
    }
}

/// Which template a templates-mode row inserts or opens.
#[derive(Clone, Debug, PartialEq)]
pub enum TemplateRowKind {
    Builtin(&'static str),
    User(String),
    /// A project-shared template, by slug in the current project's library.
    Shared(String),
    /// Arms the new-template name field to create a blank template board.
    New,
}

/// One row of the templates list.
#[derive(Clone, Debug)]
pub struct TemplateRow {
    pub kind: TemplateRowKind,
    pub title: String,
    pub sub: String,
    pub reason: Option<String>,
}

/// The palette's window state. Never saved into the drawing.
#[derive(Clone)]
pub struct CommandPaletteState {
    pub mode: PaletteMode,
    /// The search text shared by the commands and templates lists.
    pub query: TextEdit,
    /// The replacement text in Find mode.
    pub replace: TextEdit,
    /// Which Find field has the keyboard: false is the query, true is the replacement.
    pub replace_focused: bool,
    pub search: SearchOptions,
    pub hits: Vec<SearchHit>,
    pub current_hit: usize,
    /// Whether the current hit has been landed on yet; the first Enter lands on it instead of skipping past.
    pub landed: bool,
    /// Selected row in the commands or templates list.
    pub selected: usize,
    /// The name being typed when saving the selection as a template or creating a new template board.
    pub template_name: TextEdit,
    pub save_template_armed: bool,
    pub template_naming: bool,
    /// The user template whose Alt+Delete the next press confirms.
    pub template_delete_armed: Option<String>,
    /// Save through the name field into the project library instead of My templates.
    pub template_dest_shared: bool,
    /// The name slug whose existing shared template a second Save press replaces.
    pub shared_overwrite_slug: Option<String>,
    /// The slug whose existing project copy a second Copy press replaces.
    pub copy_overwrite_slug: Option<String>,
    /// The project's shared templates, as last listed. See templates::shared.
    pub shared_templates: Vec<super::templates::SharedTemplate>,
    /// An explicitly chosen project for shared templates; None follows the drawing.
    pub shared_project: Option<PathBuf>,
    /// The resolved project's label ("Shared · folder"), for the templates view.
    pub shared_project_label: Option<String>,
    /// Why the shared library could not be listed, when that happened.
    pub shared_error: Option<String>,
    /// The project resolved at the last shared-library refresh, cached so the
    /// blank-canvas quick starts never touch the filesystem to decide context.
    pub shared_project_resolved: Option<PathBuf>,
    /// Templates actually inserted in this app, most recent first (bounded,
    /// persisted beside the quick-start dismissal). See RecentTemplate.
    pub recent_templates: Vec<RecentTemplate>,
    /// A one-line explanation: why an action is disabled, what a replace did, and so on.
    pub status: Option<String>,
    /// The Styles list as last read (Default first). Refreshed each time the palette opens.
    pub styles: Vec<crate::styles::StyleInfo>,
    /// The name being typed for a new style, while the name field is armed.
    pub style_name: TextEdit,
    pub style_naming: bool,
    /// The style whose Alt+Delete the next press confirms.
    pub style_delete_armed: Option<String>,
}

impl Default for CommandPaletteState {
    fn default() -> Self {
        Self {
            mode: PaletteMode::Commands,
            query: TextEdit::new(""),
            replace: TextEdit::new(""),
            replace_focused: false,
            search: SearchOptions::default(),
            hits: Vec::new(),
            current_hit: 0,
            landed: false,
            selected: 0,
            template_name: TextEdit::new("My template"),
            save_template_armed: false,
            template_naming: false,
            template_delete_armed: None,
            template_dest_shared: false,
            shared_overwrite_slug: None,
            copy_overwrite_slug: None,
            shared_templates: Vec::new(),
            shared_project: None,
            shared_project_label: None,
            shared_error: None,
            shared_project_resolved: None,
            recent_templates: load_recent_templates(),
            status: None,
            styles: Vec::new(),
            style_name: TextEdit::new(""),
            style_naming: false,
            style_delete_armed: None,
        }
    }
}

/// Where the quick-start dismissal is kept, one small file beside the drawing data.
pub fn quick_start_path() -> Option<PathBuf> {
    std::env::var_os("CRTALO_QUICK_START_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            crate::paths::try_current()
                .ok()
                .map(|dirs| dirs.data.join("quick-start.json"))
        })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct QuickStartRecord {
    dismissed: bool,
    /// Templates the person actually inserted, most recent first. Absent in
    /// records written before recent templates were kept.
    recent_templates: Vec<RecentTemplate>,
}

/// How many recent templates are kept at all; the quick-start card shows three.
pub const MAX_RECENT_TEMPLATES: usize = 12;

/// One template the person inserted, remembered for the blank-canvas quick starts.
/// Recorded only on a successful insert, never from merely listing a library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecentTemplate {
    /// "builtin", "user" or "shared".
    pub kind: String,
    /// The built-in id, or the slug in its library.
    pub key: String,
    /// The name as it was when inserted, for the button label.
    pub name: String,
    /// The project folder for a shared template; its context when shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    /// The shared library's owner label ("Shared · folder"), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_label: Option<String>,
}

impl RecentTemplate {
    pub fn builtin(id: &str, name: &str) -> Self {
        Self {
            kind: "builtin".into(),
            key: id.into(),
            name: name.into(),
            project: None,
            owner_label: None,
        }
    }

    pub fn user(slug: &str, name: &str) -> Self {
        Self {
            kind: "user".into(),
            key: slug.into(),
            name: name.into(),
            project: None,
            owner_label: None,
        }
    }

    pub fn shared(slug: &str, name: &str, project: &Path, owner_label: &str) -> Self {
        Self {
            kind: "shared".into(),
            key: slug.into(),
            name: name.into(),
            project: Some(project.to_path_buf()),
            owner_label: Some(owner_label.into()),
        }
    }

    fn same_place(&self, other: &RecentTemplate) -> bool {
        self.kind == other.kind && self.key == other.key && self.project == other.project
    }
}

fn clean_recent_text(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// One stored recent template, checked and bounded, or None when it cannot be
/// trusted (unknown kind, unbounded key, a shared entry without a project).
fn clean_recent_template(entry: RecentTemplate) -> Option<RecentTemplate> {
    if !matches!(entry.kind.as_str(), "builtin" | "user" | "shared") {
        return None;
    }
    let key = clean_recent_text(&entry.key, 80);
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let mut name = clean_recent_text(&entry.name, 120);
    if name.is_empty() {
        name = key.clone();
    }
    let project = match entry.project {
        Some(path) if path.is_absolute() => Some(path),
        Some(_) => None,
        None => None,
    };
    if entry.kind == "shared" && project.is_none() {
        return None;
    }
    let owner_label = entry
        .owner_label
        .as_deref()
        .map(|label| clean_recent_text(label, 80))
        .filter(|label| !label.is_empty());
    Some(RecentTemplate {
        kind: entry.kind,
        key,
        name,
        project,
        owner_label,
    })
}

/// Stored recent templates, cleaned, de-duplicated (newest wins) and bounded.
pub fn bounded_recent_templates(entries: Vec<RecentTemplate>) -> Vec<RecentTemplate> {
    let mut out: Vec<RecentTemplate> = Vec::new();
    for entry in entries {
        let Some(entry) = clean_recent_template(entry) else {
            continue;
        };
        if out.iter().any(|kept| kept.same_place(&entry)) {
            continue;
        }
        out.push(entry);
        if out.len() >= MAX_RECENT_TEMPLATES {
            break;
        }
    }
    out
}

fn load_quick_start_record() -> QuickStartRecord {
    let Some(path) = quick_start_path() else {
        return QuickStartRecord::default();
    };
    std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<QuickStartRecord>(&bytes).ok())
        .unwrap_or_default()
}

fn store_quick_start_record(record: &QuickStartRecord) {
    let Some(path) = quick_start_path() else {
        return;
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(record) {
        let _ = crate::persistence::atomic_write(&path, &bytes);
    }
}

/// Whether the person has ever dismissed the blank-canvas quick starts.
pub fn load_quick_start_dismissed() -> bool {
    load_quick_start_record().dismissed
}

/// The recently inserted templates, as stored (cleaned and bounded). Read once
/// when a window's palette state is built, never per frame.
pub fn load_recent_templates() -> Vec<RecentTemplate> {
    bounded_recent_templates(load_quick_start_record().recent_templates)
}

fn save_quick_start_dismissed(dismissed: bool) {
    // Keep the recent templates that share this small record.
    let mut record = load_quick_start_record();
    record.dismissed = dismissed;
    record.recent_templates = bounded_recent_templates(record.recent_templates);
    store_quick_start_record(&record);
}

impl AppState {
    /// Whether the blank-canvas quick starts should show: a truly blank canvas, no tour, no
    /// dialog, and never after the person dismissed them. Picking a drawing tool
    /// (Draw, Annotate, or the P/K keys) also hides the card: it sits over the middle
    /// of the canvas, and the person who picked a tool is there to draw.
    pub fn quick_start_visible(&self) -> bool {
        // Headless snapshot runs set CRTALO_HIDE_QUICK_START to keep the card
        // out of panel screenshots, where it would sit over the canvas middle.
        // Humans dismiss it with Dismiss (persisted); this env override is only
        // for scripted runs and never changes the stored record.
        if std::env::var_os("CRTALO_HIDE_QUICK_START").is_some_and(|v| v != "0") {
            return false;
        }
        self.store.document.elements.is_empty()
            && self.modal == Modal::None
            && self.tool == Tool::Select
            && self.guide.tour.is_none()
            && !self.quick_start_dismissed
            && !self.presenting()
            && self.versions.preview.is_none()
    }

    /// Dismisses the quick starts for good, until 'Show quick starts' brings them back.
    pub fn dismiss_quick_start(&mut self) {
        self.quick_start_dismissed = true;
        save_quick_start_dismissed(true);
    }

    /// Brings the quick starts back (the palette action, and the empty canvas after a new
    /// drawing when they were never dismissed).
    pub fn show_quick_start(&mut self) {
        self.quick_start_dismissed = false;
        save_quick_start_dismissed(false);
    }

    fn store_recent_templates(&self) {
        store_quick_start_record(&QuickStartRecord {
            dismissed: self.quick_start_dismissed,
            recent_templates: self.command_palette.recent_templates.clone(),
        });
    }

    /// Remembers a template that was just inserted successfully, most recent
    /// first, bounded. The only writer of the recent list: listing a library
    /// or opening its rows records nothing.
    pub fn record_recent_template(&mut self, entry: RecentTemplate) {
        let Some(entry) = clean_recent_template(entry) else {
            return;
        };
        let palette = &mut self.command_palette;
        palette
            .recent_templates
            .retain(|kept| !kept.same_place(&entry));
        palette.recent_templates.insert(0, entry);
        palette.recent_templates.truncate(MAX_RECENT_TEMPLATES);
        self.store_recent_templates();
    }

    /// Forgets one recent template (its file is gone or no longer inserts),
    /// keeping the rest. Persisted only when something actually changed.
    pub fn prune_recent_template(&mut self, kind: &str, key: &str, project: Option<&Path>) {
        let before = self.command_palette.recent_templates.len();
        self.command_palette.recent_templates.retain(|entry| {
            !(entry.kind == kind && entry.key == key && entry.project.as_deref() == project)
        });
        if self.command_palette.recent_templates.len() != before {
            self.store_recent_templates();
        }
    }

    /// Drops every recent template the predicate rejects, as library refreshes
    /// do for entries that are no longer in the library they belong to.
    pub fn prune_recent_templates(&mut self, keep: impl Fn(&RecentTemplate) -> bool) {
        let before = self.command_palette.recent_templates.len();
        self.command_palette.recent_templates.retain(keep);
        if self.command_palette.recent_templates.len() != before {
            self.store_recent_templates();
        }
    }

    /// The recent templates the blank-canvas card may offer, most recent first,
    /// at most three. Decided from cached state only — the recorded list, the
    /// built-in table, and the project resolved at the last library refresh
    /// (falling back to this drawing's lexical project) — so drawing the card
    /// never reads a template file. Stored entries for another project are
    /// kept, just not offered here; entries pruned by a refresh or a failed
    /// insert are gone for good.
    ///
    /// The card no longer offers recent templates; this decision logic and the
    /// stored history stay, so the recorded list is preserved untouched.
    #[allow(dead_code)]
    pub fn quick_start_recent_templates(&self) -> Vec<RecentTemplate> {
        let current = self
            .command_palette
            .shared_project_resolved
            .clone()
            .or_else(|| {
                self.file
                    .as_deref()
                    .and_then(super::templates::shared::project_for_file)
            });
        let mut out = Vec::new();
        for entry in &self.command_palette.recent_templates {
            let offered = match entry.kind.as_str() {
                "builtin" => super::templates::BUILTIN
                    .iter()
                    .any(|def| def.id == entry.key),
                "user" => true,
                "shared" => current.is_some() && entry.project == current,
                _ => false,
            };
            if offered {
                out.push(entry.clone());
                if out.len() >= 3 {
                    break;
                }
            }
        }
        out
    }

    /// The palette is open while its modal is showing.
    pub fn palette_open(&self) -> bool {
        self.modal == Modal::CommandPalette
    }

    /// Opens the palette in Commands mode with an empty search, the way Ctrl+Shift+P does.
    pub fn open_command_palette(&mut self) {
        self.open_palette(PaletteMode::Commands);
    }

    /// Opens the palette straight in Find mode.
    pub fn open_find_mode(&mut self) {
        self.open_palette(PaletteMode::Find);
    }

    /// Opens the palette straight in Templates mode.
    pub fn open_templates_mode(&mut self) {
        self.open_palette(PaletteMode::Templates);
    }

    /// Opens Templates mode armed to save: the name field is focused and prefilled.
    /// Saving goes to My templates, as it always has.
    pub fn open_save_template_mode(&mut self) {
        self.open_palette(PaletteMode::Templates);
        self.command_palette.save_template_armed = true;
        self.command_palette.template_naming = false;
        self.command_palette.template_delete_armed = None;
        self.command_palette.template_dest_shared = false;
        self.command_palette.shared_overwrite_slug = None;
        self.command_palette.copy_overwrite_slug = None;
        if self.command_palette.template_name.text.trim().is_empty() {
            self.command_palette.template_name = TextEdit::new("My template");
        }
        self.focus_template_name();
    }

    /// Opens Templates mode armed to save into the project library instead.
    pub fn open_save_shared_template_mode(&mut self) {
        self.open_save_template_mode();
        self.command_palette.template_dest_shared = true;
    }

    /// Switches where the armed save will go. Any replace armed for the old
    /// destination is forgotten, so a second press can never replace by surprise.
    pub fn toggle_template_destination(&mut self) {
        let palette = &mut self.command_palette;
        palette.template_dest_shared = !palette.template_dest_shared;
        palette.shared_overwrite_slug = None;
        palette.copy_overwrite_slug = None;
        let shared = palette.template_dest_shared;
        palette.status = Some(
            if shared {
                "Saving to the project library (Shared) — anyone with this project can read the file"
            } else {
                "Saving to My templates"
            }
            .into(),
        );
    }

    pub(crate) fn open_palette(&mut self, mode: PaletteMode) {
        if self.gesture.is_some() || self.presenting() {
            return;
        }
        if self.modal != Modal::None && self.modal != Modal::CommandPalette {
            return;
        }
        self.popover = None;
        self.context_menu = None;
        self.refresh_user_templates();
        self.refresh_shared_templates();
        self.command_palette.styles = crate::styles::list();
        let palette = &mut self.command_palette;
        palette.mode = mode;
        palette.selected = 0;
        palette.status = None;
        palette.save_template_armed = false;
        palette.template_naming = false;
        palette.template_delete_armed = None;
        palette.style_naming = false;
        palette.style_delete_armed = None;
        palette.style_name.focused = false;
        palette.replace_focused = false;
        palette.query.focused = true;
        palette.replace.focused = false;
        palette.template_name.focused = false;
        self.modal = Modal::CommandPalette;
        if mode == PaletteMode::Find {
            self.refresh_find_hits();
        }
    }

    /// Ctrl+Shift+P: open when closed, close when open.
    pub fn toggle_command_palette(&mut self) {
        if self.palette_open() {
            self.close_command_palette();
        } else {
            self.open_command_palette();
        }
    }

    pub fn close_command_palette(&mut self) {
        if self.palette_open() {
            self.modal = Modal::None;
        }
        self.command_palette.query.focused = false;
        self.command_palette.replace.focused = false;
        self.command_palette.template_name.focused = false;
        self.command_palette.replace_focused = false;
    }

    /// Switches the open palette to another mode (the mode tabs), keeping the search text.
    pub fn switch_palette_mode(&mut self, mode: PaletteMode) {
        if !self.palette_open() {
            self.open_palette(mode);
            return;
        }
        self.command_palette.mode = mode;
        self.command_palette.selected = 0;
        self.command_palette.status = None;
        self.command_palette.save_template_armed = false;
        self.command_palette.template_naming = false;
        self.command_palette.template_delete_armed = None;
        self.command_palette.template_dest_shared = false;
        self.command_palette.shared_overwrite_slug = None;
        self.command_palette.copy_overwrite_slug = None;
        self.command_palette.style_naming = false;
        self.command_palette.style_delete_armed = None;
        self.focus_find_query();
        if mode == PaletteMode::Find {
            self.refresh_find_hits();
        }
    }

    fn focus_template_name(&mut self) {
        self.command_palette.query.focused = false;
        self.command_palette.replace.focused = false;
        self.command_palette.template_name.focused = true;
        self.command_palette.replace_focused = false;
    }

    fn focus_find_query(&mut self) {
        self.command_palette.replace_focused = false;
        self.command_palette.query.focused = true;
        self.command_palette.replace.focused = false;
        self.command_palette.template_name.focused = false;
    }

    fn focus_find_replace(&mut self) {
        self.command_palette.replace_focused = true;
        self.command_palette.query.focused = false;
        self.command_palette.replace.focused = true;
        self.command_palette.template_name.focused = false;
    }

    /// The commands list for the current query, with each row's availability. The view draws
    /// this every frame, so typed-ahead filtering needs no callback.
    pub fn palette_rows(&self) -> Vec<PaletteRow> {
        let query = self.command_palette.query.text.clone();
        search(&super::action_registry::all_actions(self), &query)
            .into_iter()
            .map(|(action, _)| {
                let reason = availability(self, &action).err();
                PaletteRow { action, reason }
            })
            .collect()
    }

    /// The templates list for the current query: built-ins first, then the person's
    /// own, then the project's shared templates under their owner label.
    pub fn template_rows(&self) -> Vec<TemplateRow> {
        let query = self.command_palette.query.text.trim().to_lowercase();
        let refusal = crate::scene::read_only_refusal(&self.store.document);
        let matches = |haystacks: &[String]| {
            query.is_empty()
                || query
                    .split_whitespace()
                    .all(|word| haystacks.iter().any(|h| h.to_lowercase().contains(word)))
        };
        let mut rows = Vec::new();
        for def in super::templates::BUILTIN {
            if matches(&[
                def.name.to_owned(),
                def.blurb.to_owned(),
                def.category.to_owned(),
            ]) {
                rows.push(TemplateRow {
                    kind: TemplateRowKind::Builtin(def.id),
                    title: def.name.to_owned(),
                    sub: format!("{} · {}", def.category, def.blurb),
                    reason: refusal.clone(),
                });
            }
        }
        for user in &self.user_templates {
            if matches(&[user.name.clone(), "my template".into(), "saved".into()]) {
                let count = if user.elements == 0 {
                    "blank".to_owned()
                } else {
                    format!("{} elements", user.elements)
                };
                rows.push(TemplateRow {
                    kind: TemplateRowKind::User(user.slug.clone()),
                    title: user.name.clone(),
                    sub: format!("My template · {count}"),
                    reason: refusal.clone(),
                });
            }
        }
        for shared in &self.command_palette.shared_templates {
            if matches(&[
                shared.name.clone(),
                shared.owner_label.clone(),
                "shared template".into(),
                "project".into(),
                shared.slug.clone(),
            ]) {
                let count = if shared.elements == 0 {
                    "blank".to_owned()
                } else {
                    format!("{} elements", shared.elements)
                };
                rows.push(TemplateRow {
                    kind: TemplateRowKind::Shared(shared.slug.clone()),
                    title: shared.name.clone(),
                    sub: format!(
                        "{} · {count} · .crtalo/templates",
                        shared.owner_label
                    ),
                    reason: refusal.clone().or_else(|| shared.blocked.clone()),
                });
            }
        }
        if matches(&[
            "new template".into(),
            "create".into(),
            "make".into(),
            "board".into(),
        ]) {
            rows.push(TemplateRow {
                kind: TemplateRowKind::New,
                title: "New template…".into(),
                sub: "Creates a blank template board and opens it".into(),
                reason: None,
            });
        }
        rows
    }

    /// Recomputes Find hits from the current query text and settings. Called on open, on every
    /// settings toggle, and from the query field's edit hook in the view.
    pub fn refresh_find_hits(&mut self) {
        self.command_palette.search.query = self.command_palette.query.text.clone();
        let claimed: HashSet<String> = self
            .claims
            .iter()
            .flat_map(|claim| claim.ids.iter().cloned())
            .collect();
        let options = self.command_palette.search.clone();
        self.command_palette.hits = super::drawing_search::find_hits(
            &self.store.document,
            &options,
            &self.selected.clone(),
            self.region,
            &claimed,
        );
        if self.command_palette.current_hit >= self.command_palette.hits.len() {
            self.command_palette.current_hit = self.command_palette.hits.len().saturating_sub(1);
        }
        self.command_palette.landed = false;
    }

    fn current_hit(&self) -> Option<&SearchHit> {
        self.command_palette
            .hits
            .get(self.command_palette.current_hit)
    }

    /// Selects the current hit's element and centres it, staying in Find mode.
    pub fn jump_to_current_hit(&mut self) {
        let Some(hit) = self.current_hit().cloned() else {
            self.command_palette.status = Some("No matches".into());
            return;
        };
        self.selected = vec![hit.element_id.clone()];
        // Fit the hit's element into the unobstructed canvas rect, so it lands clear of
        // the side panels (AI, layers, inspector, layout) once the palette closes,
        // instead of merely centring it at the current zoom.
        if let Some(e) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == hit.element_id)
        {
            let [x, y, w, h] = crate::canvas_api::geometry::element_bounds(&self.store.document, e);
            self.focus_world_rect([x, y, x + w, y + h]);
        }
        self.command_palette.landed = true;
        let total = self.command_palette.hits.len();
        let index = self.command_palette.current_hit + 1;
        self.command_palette.status =
            Some(format!("Hit {index} of {total} · {}", hit.field.label()));
    }

    /// Moves to the next (or previous) hit, wrapping, and jumps to it.
    pub fn step_hit(&mut self, forward: bool) {
        let len = self.command_palette.hits.len();
        if len == 0 {
            self.command_palette.status = Some("No matches".into());
            return;
        }
        let current = self.command_palette.current_hit;
        self.command_palette.current_hit = if !self.command_palette.landed {
            current
        } else if forward {
            (current + 1) % len
        } else if current == 0 {
            len - 1
        } else {
            current - 1
        };
        self.jump_to_current_hit();
    }

    /// Replaces the current hit when it is editable; locked and claimed hits explain themselves.
    pub fn replace_current_hit(&mut self) {
        let Some(hit) = self.current_hit().cloned() else {
            self.command_palette.status = Some("No matches".into());
            return;
        };
        if let Some(reason) = hit.skip_reason() {
            self.command_palette.status = Some(format!("Skipped: that text is {reason}"));
            return;
        }
        let replacement = self.command_palette.replace.text.clone();
        match super::drawing_search::replace_one(&self.store.document, &hit, &replacement) {
            Some(next) => {
                self.commit(next);
                self.refresh_find_hits();
                self.jump_to_current_hit();
                self.command_palette.status = Some("Replaced 1 occurrence".into());
            }
            None => {
                self.command_palette.status = Some("That text changed; search again".into());
                self.refresh_find_hits();
            }
        }
    }

    /// Replaces every editable hit as one undo step, reporting what was protected.
    pub fn replace_all_hits(&mut self) {
        if self.command_palette.hits.is_empty() {
            self.command_palette.status = Some("No matches".into());
            return;
        }
        let replacement = self.command_palette.replace.text.clone();
        let (next, outcome) = super::drawing_search::replace_hits(
            &self.store.document,
            &self.command_palette.hits.clone(),
            &replacement,
        );
        if outcome.replaced > 0 {
            self.commit(next);
        }
        self.refresh_find_hits();
        let mut words = format!(
            "Replaced {} {}",
            outcome.replaced,
            if outcome.replaced == 1 {
                "occurrence"
            } else {
                "occurrences"
            }
        );
        if outcome.skipped_locked > 0 {
            words.push_str(&format!(" · {} locked skipped", outcome.skipped_locked));
        }
        if outcome.skipped_claimed > 0 {
            words.push_str(&format!(
                " · {} in use by AI skipped",
                outcome.skipped_claimed
            ));
        }
        self.command_palette.status = Some(words);
    }

    /// Cycles the search scope, skipping Region when no region is marked.
    pub fn cycle_search_scope(&mut self) {
        let next = self.command_palette.search.scope.next();
        if next == SearchScope::Region && self.region.is_none() {
            self.command_palette.search.scope = SearchScope::All;
            self.command_palette.status =
                Some("Mark a region first (Z tool), then search it".into());
        } else {
            self.command_palette.search.scope = next;
        }
        self.refresh_find_hits();
    }

    pub fn toggle_case_sensitive(&mut self) {
        self.command_palette.search.case_sensitive = !self.command_palette.search.case_sensitive;
        self.refresh_find_hits();
    }

    pub fn toggle_whole_word(&mut self) {
        self.command_palette.search.whole_word = !self.command_palette.search.whole_word;
        self.refresh_find_hits();
    }

    /// Saves the selection (or whole drawing) under the typed template name.
    /// To My templates it behaves as always; to the project it refuses a taken
    /// name until the person presses Save again with the warning showing.
    pub fn confirm_save_template(&mut self) {
        let name = self.command_palette.template_name.text.trim().to_owned();
        if name.is_empty() {
            self.command_palette.status = Some("Give the template a name first".into());
            return;
        }
        if self.command_palette.template_dest_shared {
            self.confirm_save_shared_template(&name);
            return;
        }
        match self.save_as_user_template(&name) {
            Ok(slug) => {
                self.command_palette.save_template_armed = false;
                self.command_palette.status = Some(format!("Saved template “{name}” ({slug})"));
                self.focus_find_query();
                self.command_palette.mode = PaletteMode::Templates;
                self.command_palette.query.focused = true;
                self.command_palette.template_name.focused = false;
            }
            Err(error) => {
                self.command_palette.status = Some(error);
            }
        }
    }

    fn confirm_save_shared_template(&mut self, name: &str) {
        let slug = crate::stamps::slug_of(name);
        let Some(project) = self.shared_project() else {
            self.command_palette.status = Some(
                self.command_palette
                    .shared_error
                    .clone()
                    .unwrap_or_else(|| {
                        "No project for shared templates: open a drawing kept in a project’s .crtalo/drawings folder, or choose a project first".into()
                    }),
            );
            return;
        };
        let label = self
            .command_palette
            .shared_project_label
            .clone()
            .unwrap_or_else(|| super::templates::shared::owner_label(&project));
        let armed = self.command_palette.shared_overwrite_slug.as_deref() == Some(slug.as_str());
        if !armed && super::templates::shared::template_exists(&project, &slug) {
            self.command_palette.shared_overwrite_slug = Some(slug.clone());
            self.command_palette.status = Some(format!(
                "“{name}” already exists in {label} (.crtalo/templates) — press Save again to replace it"
            ));
            return;
        }
        match self.save_as_shared_template(name, armed) {
            Ok(saved) => {
                self.command_palette.save_template_armed = false;
                self.command_palette.shared_overwrite_slug = None;
                self.command_palette.status = Some(format!(
                    "Saved shared template “{name}” in {label} ({saved})"
                ));
                self.focus_find_query();
                self.command_palette.mode = PaletteMode::Templates;
                self.command_palette.query.focused = true;
                self.command_palette.template_name.focused = false;
            }
            Err(error) => {
                self.command_palette.status = Some(error);
            }
        }
    }

    /// Copies the selected template row to the other library: My template to the
    /// project, shared template to My templates. Copying to the project refuses
    /// a taken name until pressed again with the warning showing; copying to My
    /// templates never replaces, it takes the next free name.
    pub fn copy_selected_template(&mut self) {
        let rows = self.template_rows();
        self.clamp_selected(rows.len());
        let Some(row) = rows.get(self.command_palette.selected).cloned() else {
            self.command_palette.status = Some("No template selected to copy".into());
            return;
        };
        match &row.kind {
            TemplateRowKind::Builtin(_) => {
                self.command_palette.status = Some(
                    "Built-in templates have no file to copy; insert one, select it, then Save to project"
                        .into(),
                );
            }
            TemplateRowKind::User(slug) => {
                let slug = slug.clone();
                let Some(project) = self.shared_project() else {
                    self.command_palette.status = Some(
                        self.command_palette.shared_error.clone().unwrap_or_else(|| {
                            "No project for shared templates: open a drawing kept in a project’s .crtalo/drawings folder, or choose a project first".into()
                        }),
                    );
                    return;
                };
                let label = self
                    .command_palette
                    .shared_project_label
                    .clone()
                    .unwrap_or_else(|| super::templates::shared::owner_label(&project));
                let dest = crate::stamps::slug_of(&row.title);
                let armed =
                    self.command_palette.copy_overwrite_slug.as_deref() == Some(dest.as_str());
                if !armed && super::templates::shared::template_exists(&project, &dest) {
                    self.command_palette.copy_overwrite_slug = Some(dest);
                    self.command_palette.status = Some(format!(
                        "“{}” already exists in {label} (.crtalo/templates) — press Copy again to replace the project copy",
                        row.title
                    ));
                    return;
                }
                match self.copy_user_template_to_shared(&slug, armed) {
                    Ok(saved) => {
                        self.command_palette.copy_overwrite_slug = None;
                        self.command_palette.status =
                            Some(format!("Copied “{}” to {label} ({saved})", row.title));
                    }
                    Err(error) => {
                        self.command_palette.status = Some(error);
                    }
                }
            }
            TemplateRowKind::Shared(slug) => {
                let slug = slug.clone();
                match self.copy_shared_template_to_mine(&slug) {
                    Ok(saved) => {
                        self.command_palette.status =
                            Some(format!("Copied “{}” to My templates ({saved})", row.title));
                    }
                    Err(error) => {
                        self.command_palette.status = Some(error);
                    }
                }
            }
            TemplateRowKind::New => {
                self.command_palette.status =
                    Some("Pick a template first, then press Alt+C".into());
            }
        }
    }

    fn clamp_selected(&mut self, len: usize) {
        if len == 0 {
            self.command_palette.selected = 0;
        } else if self.command_palette.selected >= len {
            self.command_palette.selected = len - 1;
        }
    }

    /// Runs the selected row of the current mode. Commands and templates close the palette
    /// first, so their handlers see the canvas; Find stays open to jump and replace.
    pub fn execute_selected(&mut self, tx: &mut Tx) {
        match self.command_palette.mode {
            PaletteMode::Commands => {
                let rows = self.palette_rows();
                self.clamp_selected(rows.len());
                let Some(row) = rows.get(self.command_palette.selected).cloned() else {
                    return;
                };
                if let Some(reason) = &row.reason {
                    self.command_palette.status = Some(reason.clone());
                    return;
                }
                let action = row.action.clone();
                self.close_command_palette();
                super::action_registry::execute(self, &action, tx);
            }
            PaletteMode::Templates => {
                if self.command_palette.template_naming
                    && self.command_palette.template_name.focused
                {
                    self.confirm_new_template_board();
                    return;
                }
                if self.command_palette.save_template_armed
                    && self.command_palette.template_name.focused
                {
                    self.confirm_save_template();
                    return;
                }
                let rows = self.template_rows();
                self.clamp_selected(rows.len());
                let Some(row) = rows.get(self.command_palette.selected).cloned() else {
                    return;
                };
                if let Some(reason) = &row.reason {
                    self.command_palette.status = Some(reason.clone());
                    return;
                }
                if row.kind == TemplateRowKind::New {
                    self.arm_new_template_board();
                    return;
                }
                self.close_command_palette();
                match &row.kind {
                    TemplateRowKind::Builtin(id) => self.insert_builtin_template(id),
                    TemplateRowKind::User(slug) => {
                        let slug = slug.clone();
                        self.insert_user_template(&slug);
                    }
                    TemplateRowKind::Shared(slug) => {
                        let slug = slug.clone();
                        self.insert_shared_template(&slug);
                    }
                    TemplateRowKind::New => {}
                }
            }
            PaletteMode::Styles => self.style_enter(),
            PaletteMode::Find => {
                self.step_hit(true);
            }
        }
    }

    /// The palette's own keys, called from 'on_key' while its modal is open. Returns true when
    /// the key was taken; typed text falls through to the focused field.
    pub fn palette_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let cmd = ev.mods.cmd || ev.mods.ctrl;
        // Ctrl+Shift+P toggles the palette shut from inside itself.
        let toggle_key =
            matches!(&ev.key, Key::Command('p')) || matches!(&ev.key, Key::Text(c) if c == "P");
        if cmd && ev.mods.shift && !ev.mods.alt && toggle_key {
            self.close_command_palette();
            return true;
        }
        if matches!(ev.key, Key::Escape) {
            self.close_command_palette();
            return true;
        }
        // Styles mode: Alt+E edits, Alt+D duplicates, Alt+Delete deletes (style_ui.rs).
        if ev.mods.alt && !cmd && self.style_alt_key(ev) {
            return true;
        }
        // Templates mode: Alt+N new drawing, Alt+E edits, Alt+D duplicates, Alt+C copies, Alt+S toggles dest, Alt+Delete deletes (template_ui.rs).
        if ev.mods.alt && !cmd && self.template_alt_key(ev) {
            return true;
        }
        match self.command_palette.mode {
            PaletteMode::Find => self.find_key(ev, tx),
            PaletteMode::Commands | PaletteMode::Templates | PaletteMode::Styles => {
                self.list_key(ev, tx)
            }
        }
    }

    fn list_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        // Any key but Alt+Delete (taken before this) moves or types: the Alt+Delete confirmation lapses.
        self.command_palette.style_delete_armed = None;
        self.command_palette.template_delete_armed = None;
        let len = match self.command_palette.mode {
            PaletteMode::Templates => self.template_rows().len(),
            PaletteMode::Styles => self.style_rows().len(),
            _ => self.palette_rows().len(),
        };
        match &ev.key {
            Key::Up => {
                self.command_palette.selected = self.command_palette.selected.saturating_sub(1);
                true
            }
            Key::Down => {
                if len > 0 {
                    self.command_palette.selected =
                        (self.command_palette.selected + 1).min(len - 1);
                }
                true
            }
            Key::PageUp => {
                self.command_palette.selected = self.command_palette.selected.saturating_sub(10);
                true
            }
            Key::PageDown => {
                if len > 0 {
                    self.command_palette.selected =
                        (self.command_palette.selected + 10).min(len - 1);
                }
                true
            }
            Key::Home => {
                self.command_palette.selected = 0;
                true
            }
            Key::End => {
                if len > 0 {
                    self.command_palette.selected = len - 1;
                }
                true
            }
            Key::Enter => {
                // In the new-template or save-template name field, Enter submits rather than inserts.
                if self.command_palette.mode == PaletteMode::Templates
                    && self.command_palette.template_naming
                    && self.command_palette.template_name.focused
                {
                    self.confirm_new_template_board();
                } else if self.command_palette.mode == PaletteMode::Templates
                    && self.command_palette.save_template_armed
                    && self.command_palette.template_name.focused
                {
                    self.confirm_save_template();
                } else {
                    self.execute_selected(tx);
                }
                true
            }
            Key::Tab => {
                let mode = self.command_palette.mode;
                self.command_palette.mode = if ev.mods.shift {
                    mode.prev()
                } else {
                    mode.next()
                };
                self.command_palette.selected = 0;
                self.command_palette.save_template_armed = false;
                self.command_palette.template_naming = false;
                self.command_palette.template_delete_armed = None;
                self.command_palette.template_dest_shared = false;
                self.command_palette.shared_overwrite_slug = None;
                self.command_palette.copy_overwrite_slug = None;
                self.command_palette.style_naming = false;
                self.focus_find_query();
                if self.command_palette.mode == PaletteMode::Find {
                    self.refresh_find_hits();
                }
                true
            }
            _ => false,
        }
    }

    fn find_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let cmd = ev.mods.cmd || ev.mods.ctrl;
        match &ev.key {
            Key::Enter if ev.mods.alt && !cmd => {
                self.replace_current_hit();
                true
            }
            Key::Enter if cmd => {
                self.replace_all_hits();
                true
            }
            Key::Enter if ev.mods.shift => {
                self.step_hit(false);
                true
            }
            Key::Enter => {
                self.step_hit(true);
                true
            }
            Key::Down => {
                self.step_hit(true);
                true
            }
            Key::Up => {
                self.step_hit(false);
                true
            }
            Key::PageDown => {
                for _ in 0..5 {
                    self.step_hit(true);
                }
                true
            }
            Key::PageUp => {
                for _ in 0..5 {
                    self.step_hit(false);
                }
                true
            }
            Key::Tab if ev.mods.shift => {
                self.focus_find_query();
                true
            }
            Key::Tab => {
                if self.command_palette.replace_focused {
                    self.focus_find_query();
                } else {
                    self.focus_find_replace();
                }
                true
            }
            _ => {
                let _ = tx;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Element;

    fn state_with_text() -> AppState {
        let mut s = crate::app::tests::state();
        let mut a = Element::new("rect", 0.0, 0.0);
        a.id = "a".into();
        a.label = Some("The quick brown Fox".into());
        let mut b = Element::new("rect", 400.0, 0.0);
        b.id = "b".into();
        b.label = Some("fox and Fox".into());
        b.locked = true;
        s.store.document.elements = vec![a, b];
        s
    }

    #[test]
    fn find_mode_jumps_selects_and_reports() {
        let mut s = state_with_text();
        s.open_find_mode();
        assert!(s.palette_open());
        s.command_palette.query = TextEdit::new("fox");
        s.refresh_find_hits();
        assert_eq!(s.command_palette.hits.len(), 3, "one in a, two in locked b");
        s.step_hit(true);
        assert_eq!(s.selected, vec!["a".to_string()]);
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("Hit 1 of 3")
        );
        s.step_hit(true);
        assert_eq!(
            s.selected,
            vec!["b".to_string()],
            "stepping lands on the locked hit too"
        );
    }

    #[test]
    fn find_jump_fits_the_hit_into_the_unobstructed_rect() {
        let mut s = state_with_text();
        s.open_find_mode();
        s.command_palette.query = TextEdit::new("fox");
        s.refresh_find_hits();
        let before = s.store.document.viewport.clone();
        s.step_hit(true);
        assert_eq!(s.selected, vec!["a".to_string()]);
        assert_ne!(
            s.store.document.viewport, before,
            "the jump runs even with the palette modal open"
        );
        let [left, top, right, bottom] = s.unobstructed_canvas_rect();
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a")
            .unwrap();
        let [x, y, w, h] = crate::canvas_api::geometry::element_bounds(&s.store.document, e);
        let [sx0, sy0] = s.world_to_screen(x, y);
        let [sx1, sy1] = s.world_to_screen(x + w, y + h);
        assert!(
            sx0 >= left && sy0 >= top && sx1 <= right && sy1 <= bottom,
            "hit bounds screen ({sx0},{sy0})-({sx1},{sy1}) outside unobstructed ({left},{top})-({right},{bottom})"
        );
    }

    #[test]
    fn replace_current_skips_locked_and_replace_all_is_one_undo() {
        let mut s = state_with_text();
        s.open_find_mode();
        s.command_palette.query = TextEdit::new("fox");
        s.command_palette.replace = TextEdit::new("owl");
        s.refresh_find_hits();
        // Jump to a locked hit and try to replace it: refused with a reason.
        s.command_palette.current_hit = 1;
        s.replace_current_hit();
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("locked")
        );
        assert_eq!(
            s.store.document.elements[1].label.as_deref(),
            Some("fox and Fox")
        );
        // Replace all changes only the editable hit, in one commit.
        let revision = s.store.revision;
        s.replace_all_hits();
        assert_eq!(s.store.revision, revision + 1, "one undo step");
        assert_eq!(
            s.store.document.elements[0].label.as_deref(),
            Some("The quick brown owl")
        );
        assert_eq!(
            s.store.document.elements[1].label.as_deref(),
            Some("fox and Fox")
        );
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("2 locked skipped"),
            "{}",
            s.command_palette.status.clone().unwrap_or_default()
        );
        // And one undo brings the original text back.
        assert!(s.store.can_undo());
        s.store.undo();
        assert_eq!(
            s.store.document.elements[0].label.as_deref(),
            Some("The quick brown Fox")
        );
    }

    #[test]
    fn claimed_hits_are_skipped_by_replace_all() {
        let mut s = state_with_text();
        s.open_find_mode();
        s.command_palette.query = TextEdit::new("fox");
        s.command_palette.replace = TextEdit::new("owl");
        // A claim over element a, as a running AI job would hold.
        use crate::claims::Holder;
        let id = s
            .claims
            .request(
                &s.store.document,
                Holder::Run {
                    session: "test".into(),
                },
                crate::claims::Area::Elements {
                    ids: vec!["a".into()],
                    rect: [0.0, 0.0, 10.0, 10.0],
                },
                "test",
                true,
            )
            .expect("claim taken");
        let _ = id;
        s.refresh_find_hits();
        assert!(
            s.command_palette.hits.iter().any(|h| h.claimed),
            "claimed hit is flagged"
        );
        s.replace_all_hits();
        assert_eq!(
            s.store.document.elements[0].label.as_deref(),
            Some("The quick brown Fox"),
            "claimed text untouched"
        );
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("in use by AI skipped")
        );
    }

    #[test]
    fn scope_cycle_skips_region_without_a_region() {
        let mut s = state_with_text();
        s.open_find_mode();
        s.command_palette.query = TextEdit::new("fox");
        s.cycle_search_scope();
        assert_eq!(s.command_palette.search.scope, SearchScope::Selection);
        s.selected = vec!["a".into()];
        s.refresh_find_hits();
        assert_eq!(s.command_palette.hits.len(), 1);
        s.cycle_search_scope();
        assert_eq!(s.command_palette.search.scope, SearchScope::Visible);
        s.cycle_search_scope();
        assert_eq!(
            s.command_palette.search.scope,
            SearchScope::All,
            "region skipped, wrapped to All"
        );
    }

    #[test]
    fn palette_rows_carry_disabled_reasons_and_execute_closes() {
        let mut s = state_with_text();
        s.open_command_palette();
        let rows = s.palette_rows();
        let undo = rows
            .iter()
            .find(|r| r.action.id == "edit.undo")
            .expect("undo listed");
        assert!(undo.reason.is_some(), "nothing to undo yet, and it says so");
        let run = rows
            .iter()
            .find(|r| r.action.id == "edit.select-all")
            .unwrap();
        assert!(run.enabled());
        // Executing the selected enabled row closes the palette and selects all.
        s.command_palette.selected = rows
            .iter()
            .position(|r| r.action.id == "edit.select-all")
            .unwrap();
        let mut tx = rune::Tx::default();
        s.execute_selected(&mut tx);
        assert!(!s.palette_open());
        assert_eq!(
            s.selected,
            vec!["a".to_string()],
            "select-all skips the locked box"
        );
    }

    #[test]
    fn quick_start_visibility_respects_tour_modal_and_dismissal() {
        let mut s = crate::app::tests::state();
        assert!(s.quick_start_visible(), "blank canvas shows quick starts");
        s.start_tour();
        assert!(!s.quick_start_visible(), "the tour wins");
        s.finish_tour();
        s.modal = Modal::Help;
        assert!(!s.quick_start_visible(), "a dialog wins");
        s.modal = Modal::None;
        s.dismiss_quick_start();
        assert!(!s.quick_start_visible(), "dismissed stays dismissed");
        s.show_quick_start();
        assert!(s.quick_start_visible());
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = "x".into();
        s.store.document.elements.push(e);
        assert!(
            !s.quick_start_visible(),
            "a non-blank canvas never shows them"
        );
    }

    #[test]
    fn picking_a_drawing_tool_hides_the_quick_start_card() {
        let mut s = crate::app::tests::state();
        assert!(s.quick_start_visible());
        s.tool = Tool::Pen;
        assert!(!s.quick_start_visible(), "Draw picked: the card makes way");
        s.tool = Tool::Callout;
        assert!(
            !s.quick_start_visible(),
            "Annotate picked: the card makes way"
        );
        s.tool = Tool::Select;
        assert!(
            s.quick_start_visible(),
            "back to Select on a blank canvas, the card returns"
        );
    }

    #[test]
    fn recent_templates_stay_bounded_deduped_and_prunable() {
        // Pure cleaning: unknown kinds, relative projects and duplicates go.
        let cleaned = bounded_recent_templates(vec![
            RecentTemplate::user("mine", "Mine"),
            RecentTemplate {
                kind: "mystery".into(),
                key: "x".into(),
                name: "X".into(),
                project: None,
                owner_label: None,
            },
            RecentTemplate::user("mine", "Mine again"),
            RecentTemplate {
                kind: "shared".into(),
                key: "team".into(),
                name: "Team".into(),
                project: Some(PathBuf::from("relative/proj")),
                owner_label: None,
            },
        ]);
        assert_eq!(cleaned.len(), 1);
        assert_eq!(cleaned[0].name, "Mine", "the first (newest) spelling wins");

        let mut s = crate::app::tests::state();
        s.command_palette.recent_templates.clear();
        s.record_recent_template(RecentTemplate::user("mine", "Mine"));
        s.record_recent_template(RecentTemplate::builtin("flowchart", "Flowchart"));
        s.record_recent_template(RecentTemplate::user("mine", "Mine, again"));
        let recents = &s.command_palette.recent_templates;
        assert_eq!(recents.len(), 2, "re-inserting moves, never duplicates");
        assert_eq!(recents[0].key, "mine");
        assert_eq!(recents[0].name, "Mine, again");
        for n in 0..20 {
            s.record_recent_template(RecentTemplate::user(&format!("u{n}"), "U"));
        }
        assert_eq!(
            s.command_palette.recent_templates.len(),
            MAX_RECENT_TEMPLATES,
            "the stored list is bounded"
        );
        assert_eq!(s.command_palette.recent_templates[0].key, "u19");
        s.prune_recent_template("user", "u19", None);
        assert_eq!(s.command_palette.recent_templates[0].key, "u18");
        s.prune_recent_template("user", "not-there", None);
        assert_eq!(
            s.command_palette.recent_templates.len(),
            MAX_RECENT_TEMPLATES - 1,
            "pruning an absent entry changes nothing"
        );
    }

    #[test]
    fn quick_start_recents_respect_the_current_project_without_reading_files() {
        let mut s = crate::app::tests::state();
        let proj_a = PathBuf::from("/work/proj-a");
        let proj_b = PathBuf::from("/work/proj-b");
        s.file = Some(proj_a.join(".crtalo/drawings/demo.rune-canvas.json"));
        s.command_palette.recent_templates = vec![
            RecentTemplate::builtin("flowchart", "Flowchart"),
            RecentTemplate::builtin("nope", "Gone starter"),
            RecentTemplate::user("mine", "Mine"),
            RecentTemplate::shared("team", "Team", &proj_a, "Shared · proj-a"),
            RecentTemplate::shared("team", "Team", &proj_b, "Shared · proj-b"),
            RecentTemplate::user("second", "Second"),
        ];
        let offered = s.quick_start_recent_templates();
        let keys: Vec<(&str, &str)> = offered
            .iter()
            .map(|e| (e.kind.as_str(), e.key.as_str()))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("builtin", "flowchart"),
                ("user", "mine"),
                ("shared", "team"),
            ],
            "unknown starters and other projects' templates are not offered, capped at three"
        );
        // The cached resolution (last library refresh) wins over the lexical path.
        s.command_palette.shared_project_resolved = Some(proj_b.clone());
        let offered = s.quick_start_recent_templates();
        assert_eq!(offered.len(), 3);
        assert_eq!(
            offered[2].project.as_deref(),
            Some(proj_b.as_path()),
            "the resolved project decides shared context"
        );
    }

    fn shared_project(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "crtalo-palette-shared-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let project = root.join("proj");
        std::fs::create_dir_all(project.join(".crtalo").join("drawings")).expect("project made");
        project
    }

    fn shared_template(
        slug: &str,
        blocked: Option<String>,
    ) -> crate::app::templates::SharedTemplate {
        crate::app::templates::SharedTemplate {
            slug: slug.into(),
            name: "Team starter".into(),
            elements: 3,
            project: std::path::PathBuf::from("/work/proj"),
            dir: std::path::PathBuf::from("/work/proj/.crtalo/templates"),
            owner_label: "Shared · proj".into(),
            blocked,
        }
    }

    #[test]
    fn template_rows_list_shared_templates_after_mine_with_their_owner() {
        let mut s = state_with_text();
        s.user_templates = vec![super::super::templates::UserTemplate {
            slug: "mine".into(),
            name: "Mine".into(),
            elements: 2,
        }];
        s.command_palette.shared_templates = vec![
            shared_template("team", None),
            shared_template("blocked", Some("Uses a component reference".into())),
        ];
        let rows = s.template_rows();
        let user_at = rows
            .iter()
            .position(|r| r.kind == TemplateRowKind::User("mine".into()))
            .expect("my template listed");
        let shared: Vec<&TemplateRow> = rows
            .iter()
            .skip(user_at + 1)
            .filter(|r| matches!(r.kind, TemplateRowKind::Shared(_)))
            .collect();
        assert_eq!(shared.len(), 2, "shared rows follow my templates");
        assert!(shared[0].sub.contains("Shared · proj"), "{}", shared[0].sub);
        assert!(
            shared[0].sub.contains(".crtalo/templates"),
            "{}",
            shared[0].sub
        );
        assert!(shared[0].reason.is_none());
        assert!(
            shared[1]
                .reason
                .as_deref()
                .unwrap_or("")
                .contains("component"),
            "a blocked shared template explains itself in the row"
        );
        // The owner and the library name are searchable, like the other rows.
        s.command_palette.query = TextEdit::new("shared proj");
        let rows = s.template_rows();
        assert!(
            !rows.is_empty()
                && rows
                    .iter()
                    .all(|r| matches!(r.kind, TemplateRowKind::Shared(_))),
            "searching the owner lists only shared templates"
        );
    }

    #[test]
    fn saving_to_the_project_warns_once_then_replaces() {
        let project = shared_project("save");
        let mut s = state_with_text();
        s.file = Some(
            project
                .join(".crtalo")
                .join("drawings")
                .join("demo.rune-canvas.json"),
        );
        s.selected = vec!["a".into()];
        s.open_save_shared_template_mode();
        assert!(s.command_palette.template_dest_shared);
        s.command_palette.template_name = TextEdit::new("Team starter");
        s.confirm_save_template();
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("Saved shared template"),
            "{:?}",
            s.command_palette.status
        );

        s.store.document.elements[0].label = Some("Changed".into());
        s.open_save_shared_template_mode();
        s.command_palette.template_name = TextEdit::new("Team starter");
        s.confirm_save_template();
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("already exists"),
            "first press only warns: {:?}",
            s.command_palette.status
        );
        let loaded =
            super::super::templates::shared::load_shared(&project, "team-starter").expect("loads");
        assert_eq!(
            loaded.document.elements[0].label.as_deref(),
            Some("The quick brown Fox")
        );

        s.confirm_save_template();
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("Saved shared template"),
            "second press replaces: {:?}",
            s.command_palette.status
        );
        assert_eq!(s.command_palette.shared_overwrite_slug, None);
        let loaded =
            super::super::templates::shared::load_shared(&project, "team-starter").expect("loads");
        assert_eq!(
            loaded.document.elements[0].label.as_deref(),
            Some("Changed")
        );
        let _ = std::fs::remove_dir_all(project.parent().unwrap());
    }

    #[test]
    fn alt_s_switches_destination_and_alt_c_copies_the_selected_row() {
        let mut s = state_with_text();
        s.open_templates_mode();
        let mut tx = rune::Tx::default();
        let alt = |c: char| KeyEvent {
            key: Key::Command(c),
            mods: rune::Mods {
                alt: true,
                ..Default::default()
            },
        };
        assert!(s.palette_key(&alt('s'), &mut tx));
        assert!(
            s.command_palette.template_dest_shared,
            "Alt+S to the project"
        );
        assert!(s.palette_key(&alt('s'), &mut tx));
        assert!(
            !s.command_palette.template_dest_shared,
            "Alt+S back to mine"
        );
        // The first row is a built-in: copying explains instead of acting.
        s.command_palette.selected = 0;
        assert!(s.palette_key(&alt('c'), &mut tx));
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("Built-in templates have no file to copy"),
            "{:?}",
            s.command_palette.status
        );
    }

    #[test]
    fn copying_a_mine_template_to_the_project_warns_then_replaces() {
        let project = shared_project("copy");
        let root = project.parent().unwrap().to_path_buf();
        let mine_dir = root.join("mine");
        let mut s = state_with_text();
        s.file = Some(
            project
                .join(".crtalo")
                .join("drawings")
                .join("demo.rune-canvas.json"),
        );
        s.template_dir = Some(mine_dir);
        s.selected = vec!["a".into()];
        s.save_as_user_template("Shared name")
            .expect("my template saved");
        // The project already has one under that name, with other contents.
        let mut other = Element::new("rect", 0.0, 0.0);
        other.id = "other".into();
        other.label = Some("Project version".into());
        super::super::templates::shared::save_shared(
            &project,
            "Shared name",
            vec![other],
            &s.assets,
            false,
        )
        .expect("project template seeded");
        s.refresh_shared_templates();
        s.refresh_user_templates();

        let rows = s.template_rows();
        s.command_palette.selected = rows
            .iter()
            .position(|r| matches!(r.kind, TemplateRowKind::User(_)))
            .expect("my row listed");
        s.copy_selected_template();
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("already exists"),
            "first copy press only warns: {:?}",
            s.command_palette.status
        );
        assert_eq!(
            s.command_palette.copy_overwrite_slug.as_deref(),
            Some("shared-name")
        );

        s.copy_selected_template();
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("Copied “Shared name” to Shared · proj"),
            "{:?}",
            s.command_palette.status
        );
        let loaded =
            super::super::templates::shared::load_shared(&project, "shared-name").expect("loads");
        assert_eq!(
            loaded.document.elements[0].label.as_deref(),
            Some("The quick brown Fox"),
            "the deliberate second press replaced the project copy"
        );

        // Copying the shared row back never replaces a mine template.
        let rows = s.template_rows();
        s.command_palette.selected = rows
            .iter()
            .position(|r| matches!(r.kind, TemplateRowKind::Shared(_)))
            .expect("shared row listed");
        s.copy_selected_template();
        assert!(
            s.command_palette
                .status
                .as_deref()
                .unwrap_or("")
                .contains("Copied “Shared name” to My templates (shared-name-2)"),
            "{:?}",
            s.command_palette.status
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
