//! Templates in the app: creating, opening, duplicating, deleting template boards,
//! opening a new drawing from a template, pasting a template, and the template board bottom bar's Save template.
//! Mirrors `style_ui.rs` without compile.
use super::command_palette::{PaletteMode, TemplateRow, TemplateRowKind};
use super::{AppState, DocumentAction};
use rune::{Key, KeyEvent, TextEdit};
use std::path::PathBuf;

/// What the template board bar shows and waits for.
#[derive(Default)]
pub struct TemplateBarState {
    /// The board's template: `(slug, name)`. Cached so the bar never reads disk per frame.
    pub board: Option<(String, String)>,
    /// The file the cache was made for.
    board_file: Option<PathBuf>,
    /// The last save's line: `Saving…`, `Saved template`, or the error.
    pub status: Option<String>,
    /// A save waiting to finish flushing: `(slug, error before save)`.
    pending: Option<(String, Option<String>)>,
    /// Whether a save was in flight on the previous poll (detects Ctrl+S saves).
    was_saving: bool,
    /// Last `saved_revision` observed on the active template board.
    last_saved_revision: Option<u64>,
}

/// The palette commands that act on template boards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateCommand {
    New,
    NewDrawing,
    Edit,
    Duplicate,
    Delete,
}

impl AppState {
    /// Opens Templates mode with the new-template name field armed.
    pub fn open_new_template_mode(&mut self) {
        self.open_palette(PaletteMode::Templates);
        self.arm_new_template_board();
    }

    pub(crate) fn arm_new_template_board(&mut self) {
        let palette = &mut self.command_palette;
        palette.template_naming = true;
        palette.template_delete_armed = None;
        palette.template_name = TextEdit::new("");
        palette.query.focused = false;
        palette.replace.focused = false;
        palette.style_name.focused = false;
        palette.template_name.focused = true;
    }

    /// Creates a blank template board from the typed name and opens it in a tab.
    pub fn confirm_new_template_board(&mut self) {
        let name = self.command_palette.template_name.text.trim().to_owned();
        if name.is_empty() {
            self.command_palette.status = Some("Give the template a name first".into());
            return;
        }
        match self.create_user_template_board(&name) {
            Ok((_, board)) => self.open_template_board(
                board,
                format!("Made template “{name}”. Design the canvas, then click Save template."),
            ),
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// Opens a template board file in the window, closing the palette first.
    pub(crate) fn open_template_board(&mut self, board: PathBuf, note: String) {
        self.command_palette.template_naming = false;
        self.command_palette.template_delete_armed = None;
        self.close_command_palette();
        self.open_recent(board.clone());
        // Legacy user templates saved with `embed_assets = false` keep images in `<slug>.assets`.
        if let Some(slug) = self.slug_of_user_board(&board)
            && !self.store.document.embed_assets
        {
            let legacy_assets = self.template_folder().join(format!("{slug}.assets"));
            if legacy_assets.is_dir() {
                let _ = crate::templates::materialise_document_assets(
                    &self.store.document,
                    Some(&legacy_assets),
                    &self.assets,
                );
                self.store.document.embed_assets = true;
            }
        }
        self.status = note;
    }

    fn selected_template_row(&mut self) -> Option<TemplateRow> {
        let rows = self.template_rows();
        if rows.is_empty() {
            self.command_palette.selected = 0;
            return None;
        }
        if self.command_palette.selected >= rows.len() {
            self.command_palette.selected = rows.len() - 1;
        }
        rows.get(self.command_palette.selected).cloned()
    }

    /// Alt keys in Templates mode (`Alt+I`, `Alt+E`, `Alt+D`, `Alt+Delete`).
    pub(crate) fn template_alt_key(&mut self, ev: &KeyEvent) -> bool {
        if self.command_palette.mode != PaletteMode::Templates {
            return false;
        }
        if self.command_palette.template_naming && self.command_palette.template_name.focused {
            return false;
        }
        if matches!(ev.key, Key::Delete) {
            self.delete_selected_template();
            return true;
        }
        let letter = match &ev.key {
            Key::Command(c) => Some(c.to_ascii_lowercase()),
            Key::Text(c) if c.chars().count() == 1 => {
                c.chars().next().map(|c| c.to_ascii_lowercase())
            }
            _ => None,
        };
        match letter {
            Some('i') => {
                self.paste_selected_template();
                true
            }
            Some('e') => {
                self.edit_selected_template();
                true
            }
            Some('d') => {
                self.duplicate_selected_template();
                true
            }
            _ => false,
        }
    }

    /// Opens a fresh untitled drawing populated from `slug`.
    pub fn new_drawing_from_template(&mut self, slug: &str) {
        match self.load_user_template(slug) {
            Ok((document, name, assets_dir)) => {
                self.record_recent_template(super::command_palette::RecentTemplate::user(
                    slug, &name,
                ));
                self.request_document_action(DocumentAction::NewFromTemplate {
                    document,
                    source_assets: assets_dir,
                });
            }
            Err(error) => {
                self.prune_recent_template("user", slug, None);
                self.error = Some(error.clone());
                self.command_palette.status = Some(error);
            }
        }
    }

    /// Pastes a saved template's elements into the current drawing.
    pub fn paste_template(&mut self, slug: &str) {
        self.insert_user_template(slug);
    }

    /// Pastes `slug` from the palette, refusing cleanly (keeping the palette open) on read-only drawings.
    pub fn paste_template_from_palette(&mut self, slug: &str) {
        if let Some(refusal) = crate::scene::read_only_refusal(&self.store.document) {
            self.command_palette.status = Some(refusal);
            return;
        }
        self.close_command_palette();
        self.paste_template(slug);
    }

    /// Starts a fresh untitled drawing from `slug` and closes the palette.
    pub fn new_drawing_from_template_in_palette(&mut self, slug: &str) {
        self.close_command_palette();
        self.new_drawing_from_template(slug);
    }

    /// `Ctrl+Enter` in Templates mode: opens a fresh untitled drawing from the selected template.
    pub fn new_drawing_from_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        if let Some(reason) = &row.reason {
            self.command_palette.status = Some(reason.clone());
            return;
        }
        match &row.kind {
            TemplateRowKind::New => self.arm_new_template_board(),
            TemplateRowKind::Template(slug) => {
                let slug = slug.clone();
                self.new_drawing_from_template_in_palette(&slug);
            }
        }
    }

    /// `Alt+I` in Templates mode: pastes the selected template into the current drawing.
    pub fn paste_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        if let Some(reason) = &row.reason {
            self.command_palette.status = Some(reason.clone());
            return;
        }
        match &row.kind {
            TemplateRowKind::New => {
                self.command_palette.status = Some("Pick a template first, then press Alt+I".into());
            }
            TemplateRowKind::Template(slug) => {
                let slug = slug.clone();
                self.paste_template_from_palette(&slug);
            }
        }
    }

    /// Opens the template board for `slug`, closing the palette first.
    pub fn edit_template(&mut self, slug: &str) {
        match self.user_template_board_path(slug) {
            Ok(path) => self.open_template_board(path, "Opened the template board".into()),
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// `Alt+E` in Templates mode: opens the selected template's board for editing.
    pub fn edit_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        match &row.kind {
            TemplateRowKind::Template(slug) => {
                let slug = slug.clone();
                self.edit_template(&slug);
            }
            TemplateRowKind::New => {
                self.command_palette.status = Some("Pick a template first, then press Alt+E".into());
            }
        }
    }

    /// `Alt+D` in Templates mode: duplicates the selected template and opens its board.
    pub fn duplicate_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        match &row.kind {
            TemplateRowKind::New => {
                self.command_palette.status = Some("Pick a template first, then press Alt+D".into());
            }
            TemplateRowKind::Template(slug) => {
                let slug = slug.clone();
                match self.load_user_template(&slug) {
                    Ok((doc, name, assets_dir)) => {
                        match self.duplicate_user_template_from(&name, doc, assets_dir.as_deref())
                        {
                            Ok((_, board)) => self.open_template_board(
                                board,
                                "Copied the template: its board is open. Change it, then click Save template.".into(),
                            ),
                            Err(error) => self.command_palette.status = Some(error),
                        }
                    }
                    Err(error) => self.command_palette.status = Some(error),
                }
            }
        }
    }

    /// Two-step delete for a saved template: arms on first call, deletes on second call.
    pub fn delete_template(&mut self, slug: &str, title: &str) {
        if self.command_palette.template_delete_armed.as_deref() != Some(slug) {
            self.command_palette.template_delete_armed = Some(slug.to_owned());
            self.command_palette.status = Some(format!(
                "Click Delete again or press Alt+Delete again to delete {title}"
            ));
            return;
        }
        self.command_palette.template_delete_armed = None;
        let open_in_tab = (0..self.image_count()).any(|i| {
            self.image_path(i)
                .and_then(|path| self.slug_of_user_board(path))
                .as_deref()
                == Some(slug)
        });
        if open_in_tab {
            self.command_palette.status =
                Some("Close this template's board first: it is open in this window".into());
            return;
        }
        match self.delete_user_template(slug) {
            Ok(()) => {
                let len = self.template_rows().len();
                if len == 0 {
                    self.command_palette.selected = 0;
                } else if self.command_palette.selected >= len {
                    self.command_palette.selected = len - 1;
                }
                self.command_palette.status = Some(format!("Deleted “{title}”"));
            }
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// `Alt+Delete` in Templates mode: confirms on first press, deletes template on second press.
    pub fn delete_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        let slug = match &row.kind {
            TemplateRowKind::Template(slug) => slug.clone(),
            TemplateRowKind::New => {
                self.command_palette.status =
                    Some("Pick a saved template first, then press Alt+Delete".into());
                return;
            }
        };
        self.delete_template(&slug, &row.title);
    }

    /// Palette commands for templates.
    pub(crate) fn run_template_command(&mut self, command: TemplateCommand) {
        match command {
            TemplateCommand::New => self.open_new_template_mode(),
            TemplateCommand::NewDrawing => {
                self.open_templates_mode();
                self.command_palette.status = Some(
                    "Pick a template, then Ctrl+click or press Ctrl+Enter to start a new drawing from it"
                        .into(),
                );
            }
            TemplateCommand::Edit => {
                self.open_templates_mode();
                self.command_palette.status =
                    Some("Pick a template, then click Edit or press Alt+E to open its board".into());
            }
            TemplateCommand::Duplicate => {
                if let Some((slug, _)) = self.template_bar.board.clone()
                    && let Ok((doc, name, assets_dir)) = self.load_user_template(&slug)
                {
                    match self.duplicate_user_template_from(&name, doc, assets_dir.as_deref()) {
                        Ok((_, board)) => self.open_template_board(
                            board,
                            "Copied the template: its board is open. Change it, then click Save template.".into(),
                        ),
                        Err(error) => self.status = error,
                    }
                    return;
                }
                self.open_templates_mode();
                self.command_palette.status =
                    Some("Pick a template, then press Alt+D to duplicate it".into());
            }
            TemplateCommand::Delete => {
                self.open_templates_mode();
                self.command_palette.status = Some(
                    "Pick a saved template, then click Delete twice or press Alt+Delete twice to delete it"
                        .into(),
                );
            }
        }
    }

    /// Whether any user template exists for Edit/Delete availability.
    pub(crate) fn has_editable_template(&self) -> bool {
        !self.user_templates.is_empty()
    }

    /// Save template button on the template board bar: saves the file and refreshes
    /// `meta.json`'s `name` + the template list once the save lands.
    pub fn save_template_board(&mut self) {
        let Some((slug, _)) = self.template_bar.board.clone() else {
            return;
        };
        self.store.document.embed_assets = true;
        self.template_bar.status = Some("Saving…".into());
        self.template_bar.pending = Some((slug, self.error.clone()));
        self.save_drawing();
    }

    /// Once per frame: keeps the template board cache in step with the active tab's file.
    pub(crate) fn poll_template_board(&mut self) -> bool {
        let mut changed = self.sync_template_board();
        if let Some((slug, before)) = self.template_bar.pending.clone() {
            if self.error != before && self.error.is_some() {
                self.template_bar.pending = None;
                self.template_bar.status = self.error.clone();
                changed = true;
            } else if !self.saving {
                self.template_bar.pending = None;
                self.finish_template_board_save(&slug);
                changed = true;
            }
        } else if let Some((slug, _)) = self.template_bar.board.clone() {
            let save_finished = (self.template_bar.was_saving && !self.saving
                && self.error.is_none())
                || self.template_bar.last_saved_revision != Some(self.saved_revision);
            if save_finished {
                self.finish_template_board_save(&slug);
                changed = true;
            }
        }
        self.template_bar.was_saving = self.saving;
        changed
    }

    fn finish_template_board_save(&mut self, slug: &str) {
        self.template_bar.last_saved_revision = Some(self.saved_revision);
        let title = self.store.document.meta.title.trim();
        if !title.is_empty() {
            let _ = crate::templates::update_meta_in(&self.template_folder(), slug, title);
        }
        self.refresh_user_templates();
        // Keep the bar's displayed title in sync with any title edit on the document.
        self.refresh_template_bar_title();
        self.template_bar.status = Some("Saved template".into());
    }

    fn refresh_template_bar_title(&mut self) {
        if let Some((slug, _)) = &self.template_bar.board {
            let title = self.store.document.meta.title.trim();
            let name = if title.is_empty() {
                slug.clone()
            } else {
                title.to_owned()
            };
            self.template_bar.board = Some((slug.clone(), name));
        }
    }

    fn sync_template_board(&mut self) -> bool {
        if self.template_bar.board_file == self.file {
            return false;
        }
        self.template_bar.board_file = self.file.clone();
        self.template_bar.status = None;
        self.template_bar.pending = None;
        self.template_bar.was_saving = self.saving;
        self.template_bar.board = self.file.as_deref().and_then(|path| {
            let slug = self.slug_of_user_board(path)?;
            let name = crate::templates::name_of_in(&self.template_folder(), &slug)
                .ok()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| {
                    let title = self.store.document.meta.title.trim();
                    if title.is_empty() {
                        slug.clone()
                    } else {
                        title.to_owned()
                    }
                });
            Some((slug, name))
        });
        self.template_bar.last_saved_revision =
            self.template_bar.board.as_ref().map(|_| self.saved_revision);
        true
    }
}

#[cfg(test)]
#[path = "template_ui_tests.rs"]
mod tests;
