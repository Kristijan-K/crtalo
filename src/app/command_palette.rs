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
use super::{AppState, Modal};
use rune::{Key, KeyEvent, TextEdit, Tx};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

/// The palette's three modes. Tab cycles them, and the palette actions open a chosen one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaletteMode {
    #[default]
    Commands,
    Find,
    Templates,
}

impl PaletteMode {
    pub fn label(self) -> &'static str {
        match self {
            PaletteMode::Commands => "Commands",
            PaletteMode::Find => "Find & replace",
            PaletteMode::Templates => "Templates",
        }
    }

    pub fn next(self) -> PaletteMode {
        match self {
            PaletteMode::Commands => PaletteMode::Find,
            PaletteMode::Find => PaletteMode::Templates,
            PaletteMode::Templates => PaletteMode::Commands,
        }
    }

    pub fn prev(self) -> PaletteMode {
        match self {
            PaletteMode::Commands => PaletteMode::Templates,
            PaletteMode::Find => PaletteMode::Commands,
            PaletteMode::Templates => PaletteMode::Find,
        }
    }

    #[allow(dead_code)]
    pub const ORDER: [PaletteMode; 3] = [
        PaletteMode::Commands,
        PaletteMode::Find,
        PaletteMode::Templates,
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

/// Which template a templates-mode row inserts.
#[derive(Clone, Debug, PartialEq)]
pub enum TemplateRowKind {
    Builtin(&'static str),
    User(String),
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
    /// The name being typed when saving the selection as a template.
    pub template_name: TextEdit,
    pub save_template_armed: bool,
    /// A one-line explanation: why an action is disabled, what a replace did, and so on.
    pub status: Option<String>,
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
            status: None,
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
}

/// Whether the person has ever dismissed the blank-canvas quick starts.
pub fn load_quick_start_dismissed() -> bool {
    let Some(path) = quick_start_path() else {
        return false;
    };
    std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<QuickStartRecord>(&bytes).ok())
        .map(|record| record.dismissed)
        .unwrap_or(false)
}

fn save_quick_start_dismissed(dismissed: bool) {
    let Some(path) = quick_start_path() else {
        return;
    };
    let record = QuickStartRecord { dismissed };
    if let Ok(bytes) = serde_json::to_vec_pretty(&record) {
        let _ = crate::persistence::atomic_write(&path, &bytes);
    }
}

impl AppState {
    /// Whether the blank-canvas quick starts should show: a truly blank canvas, no tour, no
    /// dialog, and never after the person dismissed them.
    pub fn quick_start_visible(&self) -> bool {
        self.store.document.elements.is_empty()
            && self.modal == Modal::None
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
    pub fn open_save_template_mode(&mut self) {
        self.open_palette(PaletteMode::Templates);
        self.command_palette.save_template_armed = true;
        if self.command_palette.template_name.text.trim().is_empty() {
            self.command_palette.template_name = TextEdit::new("My template");
        }
        self.focus_template_name();
    }

    fn open_palette(&mut self, mode: PaletteMode) {
        if self.gesture.is_some() || self.presenting() {
            return;
        }
        if self.modal != Modal::None && self.modal != Modal::CommandPalette {
            return;
        }
        self.popover = None;
        self.context_menu = None;
        self.refresh_user_templates();
        let palette = &mut self.command_palette;
        palette.mode = mode;
        palette.selected = 0;
        palette.status = None;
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

    /// The templates list for the current query: built-ins first, then the person's own.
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
                rows.push(TemplateRow {
                    kind: TemplateRowKind::User(user.slug.clone()),
                    title: user.name.clone(),
                    sub: format!("My template · {} elements", user.elements),
                    reason: refusal.clone(),
                });
            }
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
    pub fn confirm_save_template(&mut self) {
        let name = self.command_palette.template_name.text.trim().to_owned();
        if name.is_empty() {
            self.command_palette.status = Some("Give the template a name first".into());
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
                self.close_command_palette();
                match &row.kind {
                    TemplateRowKind::Builtin(id) => self.insert_builtin_template(id),
                    TemplateRowKind::User(slug) => {
                        let slug = slug.clone();
                        self.insert_user_template(&slug);
                    }
                }
            }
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
        match self.command_palette.mode {
            PaletteMode::Find => self.find_key(ev, tx),
            PaletteMode::Commands | PaletteMode::Templates => self.list_key(ev, tx),
        }
    }

    fn list_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let len = match self.command_palette.mode {
            PaletteMode::Templates => self.template_rows().len(),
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
                // In the save-template name field, Enter saves rather than inserts.
                if self.command_palette.mode == PaletteMode::Templates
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
}
