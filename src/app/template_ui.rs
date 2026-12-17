//! Templates in the app: creating, opening, duplicating, deleting template boards,
//! opening a new drawing from a template, and the template board bottom bar's Save template.
//! Mirrors `style_ui.rs` without compile.
use super::command_palette::{PaletteMode, TemplateRow, TemplateRowKind};
use super::{AppState, DocumentAction};
use crate::scene::Document;
use rune::{Key, KeyEvent, TextEdit};
use std::path::PathBuf;

/// What the template board bar shows and waits for.
#[derive(Default)]
pub struct TemplateBarState {
    /// The board's template: `(slug, name, is_shared)`. Cached so the bar never reads disk per frame.
    pub board: Option<(String, String, bool)>,
    /// The file the cache was made for.
    board_file: Option<PathBuf>,
    /// The last save's line: `Saving…`, `Saved template`, or the error.
    pub status: Option<String>,
    /// A save waiting to finish flushing: `(slug, is_shared, error before save)`.
    pending: Option<(String, bool, Option<String>)>,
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
        palette.save_template_armed = false;
        palette.template_dest_shared = false;
        palette.shared_overwrite_slug = None;
        palette.copy_overwrite_slug = None;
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
        if self.command_palette.template_dest_shared {
            let slug = crate::stamps::slug_of(&name);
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
            let armed =
                self.command_palette.shared_overwrite_slug.as_deref() == Some(slug.as_str());
            if !armed && super::templates::shared::template_exists(&project, &slug) {
                self.command_palette.shared_overwrite_slug = Some(slug);
                self.command_palette.status = Some(format!(
                    "“{name}” already exists in {label} (.crtalo/templates) — press Create again to replace it"
                ));
                return;
            }
            match super::templates::shared::create_shared_board(&project, &name, armed) {
                Ok((_, board)) => {
                    self.command_palette.shared_overwrite_slug = None;
                    self.refresh_shared_templates();
                    self.open_template_board(
                        board,
                        format!("Made project template “{name}”. Design the canvas, then click Save template."),
                    );
                }
                Err(error) => self.command_palette.status = Some(error),
            }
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
        self.command_palette.save_template_armed = false;
        self.command_palette.template_delete_armed = None;
        self.close_command_palette();
        self.open_recent(board.clone());
        // Legacy user templates saved with `embed_assets = false` keep images in `<slug>.assets`.
        if let Some(slug) = self.slug_of_user_board(&board)
            && !self.store.document.embed_assets
            && let Some(dir) = self.template_folder()
        {
            let legacy_assets = crate::stamps::assets_folder(&dir, &slug);
            if legacy_assets.is_dir() {
                let _ = super::templates::shared::materialise_document_assets(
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

    /// Alt keys in Templates mode (`Alt+N`, `Alt+E`, `Alt+D`, `Alt+C`, `Alt+S`, `Alt+Delete`).
    pub(crate) fn template_alt_key(&mut self, ev: &KeyEvent) -> bool {
        if self.command_palette.mode != PaletteMode::Templates {
            return false;
        }
        let naming_or_saving = (self.command_palette.template_naming
            || self.command_palette.save_template_armed)
            && self.command_palette.template_name.focused;

        let letter = match &ev.key {
            Key::Command(c) => Some(c.to_ascii_lowercase()),
            Key::Text(c) if c.chars().count() == 1 => {
                c.chars().next().map(|c| c.to_ascii_lowercase())
            }
            _ => None,
        };
        if letter == Some('s') {
            self.toggle_template_destination();
            return true;
        }
        if naming_or_saving {
            return false;
        }
        if matches!(ev.key, Key::Delete) {
            self.delete_selected_template();
            return true;
        }
        match letter {
            Some('n') => {
                self.new_drawing_from_selected_template();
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
            Some('c') => {
                self.copy_selected_template();
                true
            }
            _ => false,
        }
    }

    /// `Alt+N` in Templates mode: opens a fresh untitled drawing populated from the selected template.
    pub fn new_drawing_from_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        if let Some(reason) = &row.reason {
            self.command_palette.status = Some(reason.clone());
            return;
        }
        match &row.kind {
            TemplateRowKind::New => {
                self.arm_new_template_board();
            }
            TemplateRowKind::Builtin(id) => {
                let Some(elements) = super::templates::builtin_elements(id) else {
                    self.command_palette.status = Some(format!("No template named {id}"));
                    return;
                };
                let mut doc = Document::default();
                doc.embed_assets = true;
                doc.elements = elements;
                self.close_command_palette();
                self.request_document_action(DocumentAction::NewFromTemplate {
                    document: doc,
                    source_assets: None,
                });
            }
            TemplateRowKind::User(slug) => {
                let slug = slug.clone();
                match self.load_user_template(&slug) {
                    Ok((document, _, assets_dir)) => {
                        self.close_command_palette();
                        self.request_document_action(DocumentAction::NewFromTemplate {
                            document,
                            source_assets: Some(assets_dir),
                        });
                    }
                    Err(error) => self.command_palette.status = Some(error),
                }
            }
            TemplateRowKind::Shared(slug) => {
                let slug = slug.clone();
                let Some(project) = self.shared_project() else {
                    self.command_palette.status = Some(
                        "No project for shared templates: open a drawing in a project’s .crtalo/drawings folder first".into(),
                    );
                    return;
                };
                match super::templates::shared::load_shared(&project, &slug) {
                    Ok(loaded) => {
                        self.close_command_palette();
                        self.request_document_action(DocumentAction::NewFromTemplate {
                            document: loaded.document,
                            source_assets: Some(loaded.assets_dir),
                        });
                    }
                    Err(error) => self.command_palette.status = Some(error),
                }
            }
        }
    }

    /// `Alt+E` in Templates mode: opens the selected My or Shared template's board for editing.
    pub fn edit_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        match &row.kind {
            TemplateRowKind::Builtin(_) => {
                self.command_palette.status = Some(
                    "Built-in templates can't be edited. Alt+D makes a copy you can change.".into(),
                );
            }
            TemplateRowKind::User(slug) => {
                let slug = slug.clone();
                match self.user_template_board_path(&slug) {
                    Ok(path) => self.open_template_board(path, "Opened the template board".into()),
                    Err(error) => self.command_palette.status = Some(error),
                }
            }
            TemplateRowKind::Shared(slug) => {
                let slug = slug.clone();
                let Some(project) = self.shared_project() else {
                    self.command_palette.status = Some(
                        "No project for shared templates: open a drawing in a project’s .crtalo/drawings folder first".into(),
                    );
                    return;
                };
                match super::templates::shared::shared_board_path(&project, &slug) {
                    Ok(path) => {
                        self.open_template_board(path, "Opened the project template board".into())
                    }
                    Err(error) => self.command_palette.status = Some(error),
                }
            }
            TemplateRowKind::New => {
                self.command_palette.status = Some("Pick a template first, then press Alt+E".into());
            }
        }
    }

    /// `Alt+D` in Templates mode: duplicates any template into My templates and opens its board.
    pub fn duplicate_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        match &row.kind {
            TemplateRowKind::New => {
                self.command_palette.status = Some("Pick a template first, then press Alt+D".into());
            }
            TemplateRowKind::Builtin(id) => {
                let Some(elements) = super::templates::builtin_elements(id) else {
                    self.command_palette.status = Some(format!("No template named {id}"));
                    return;
                };
                let mut doc = Document::default();
                doc.elements = elements;
                match self.duplicate_user_template_from(&row.title, doc, None) {
                    Ok((_, board)) => self.open_template_board(
                        board,
                        "Copied the template: its board is open. Change it, then click Save template."
                            .into(),
                    ),
                    Err(error) => self.command_palette.status = Some(error),
                }
            }
            TemplateRowKind::User(slug) => {
                let slug = slug.clone();
                match self.load_user_template(&slug) {
                    Ok((doc, name, assets_dir)) => {
                        match self.duplicate_user_template_from(&name, doc, Some(&assets_dir)) {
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
            TemplateRowKind::Shared(slug) => {
                let slug = slug.clone();
                let Some(project) = self.shared_project() else {
                    self.command_palette.status = Some(
                        "No project for shared templates: open a drawing in a project’s .crtalo/drawings folder first".into(),
                    );
                    return;
                };
                match super::templates::shared::load_shared(&project, &slug) {
                    Ok(loaded) => match self.duplicate_user_template_from(
                        &loaded.name,
                        loaded.document,
                        Some(&loaded.assets_dir),
                    ) {
                        Ok((_, board)) => self.open_template_board(
                            board,
                            "Copied the template to My templates: its board is open.".into(),
                        ),
                        Err(error) => self.command_palette.status = Some(error),
                    },
                    Err(error) => self.command_palette.status = Some(error),
                }
            }
        }
    }

    /// `Alt+Delete` in Templates mode: confirms on first press, deletes My template on second press.
    pub fn delete_selected_template(&mut self) {
        let Some(row) = self.selected_template_row() else {
            return;
        };
        let slug = match &row.kind {
            TemplateRowKind::User(slug) => slug.clone(),
            TemplateRowKind::Builtin(_) => {
                self.command_palette.status =
                    Some("Built-in templates cannot be deleted".into());
                return;
            }
            TemplateRowKind::Shared(_) => {
                self.command_palette.status = Some(
                    "Project templates live in .crtalo/templates — remove the file from the project if needed"
                        .into(),
                );
                return;
            }
            TemplateRowKind::New => {
                self.command_palette.status =
                    Some("Pick a saved template first, then press Alt+Delete".into());
                return;
            }
        };
        if self.command_palette.template_delete_armed.as_deref() != Some(slug.as_str()) {
            self.command_palette.template_delete_armed = Some(slug);
            self.command_palette.status =
                Some(format!("Press Alt+Delete again to delete {}", row.title));
            return;
        }
        self.command_palette.template_delete_armed = None;
        if self
            .file
            .as_deref()
            .and_then(|path| self.slug_of_user_board(path))
            .as_deref()
            == Some(slug.as_str())
        {
            self.command_palette.status =
                Some("Close this template's board first: it is open in this window".into());
            return;
        }
        match self.delete_user_template(&slug) {
            Ok(()) => {
                self.command_palette.status = Some(format!("Deleted “{}”", row.title));
            }
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// Palette commands for templates.
    pub(crate) fn run_template_command(&mut self, command: TemplateCommand) {
        match command {
            TemplateCommand::New => self.open_new_template_mode(),
            TemplateCommand::NewDrawing => {
                self.open_templates_mode();
                self.command_palette.status =
                    Some("Pick a template, then press Alt+N to start a new drawing from it".into());
            }
            TemplateCommand::Edit => {
                self.open_templates_mode();
                self.command_palette.status =
                    Some("Pick a template, then press Alt+E to open its board".into());
            }
            TemplateCommand::Duplicate => {
                if let Some((slug, _, is_shared)) = self.template_bar.board.clone() {
                    if is_shared {
                        if let Some(project) = self.shared_project()
                            && let Ok(loaded) =
                                super::templates::shared::load_shared(&project, &slug)
                        {
                            match self.duplicate_user_template_from(
                                &loaded.name,
                                loaded.document,
                                Some(&loaded.assets_dir),
                            ) {
                                Ok((_, board)) => self.open_template_board(
                                    board,
                                    "Copied the template to My templates: its board is open."
                                        .into(),
                                ),
                                Err(error) => self.status = error,
                            }
                            return;
                        }
                    } else if let Ok((doc, name, assets_dir)) = self.load_user_template(&slug) {
                        match self.duplicate_user_template_from(&name, doc, Some(&assets_dir)) {
                            Ok((_, board)) => self.open_template_board(
                                board,
                                "Copied the template: its board is open. Change it, then click Save template.".into(),
                            ),
                            Err(error) => self.status = error,
                        }
                        return;
                    }
                }
                self.open_templates_mode();
                self.command_palette.status =
                    Some("Pick a template, then press Alt+D to duplicate it".into());
            }
            TemplateCommand::Delete => {
                self.open_templates_mode();
                self.command_palette.status =
                    Some("Pick a saved template, then press Alt+Delete twice to delete it".into());
            }
        }
    }

    /// Whether any user or shared template exists for Edit/Delete availability.
    pub(crate) fn has_editable_template(&self) -> bool {
        !self.user_templates.is_empty() || !self.command_palette.shared_templates.is_empty()
    }

    /// Save template button on the template board bar: validates shared templates, saves the file,
    /// and refreshes the template list once the save lands.
    pub fn save_template_board(&mut self) {
        let Some((slug, _, is_shared)) = self.template_bar.board.clone() else {
            return;
        };
        if is_shared
            && let Err(error) =
                super::templates::shared::validate_shared_document(&self.store.document)
        {
            self.template_bar.status = Some(error);
            return;
        }
        self.store.document.embed_assets = true;
        self.template_bar.status = Some("Saving…".into());
        self.template_bar.pending = Some((slug, is_shared, self.error.clone()));
        self.save_drawing();
    }

    /// Once per frame: keeps the template board cache in step with the active tab's file.
    pub(crate) fn poll_template_board(&mut self) -> bool {
        let mut changed = self.sync_template_board();
        if let Some((_, is_shared, before)) = self.template_bar.pending.clone() {
            if self.error != before && self.error.is_some() {
                self.template_bar.pending = None;
                self.template_bar.status = self.error.clone();
                changed = true;
            } else if !self.saving {
                self.template_bar.pending = None;
                if is_shared {
                    self.refresh_shared_templates();
                } else {
                    self.refresh_user_templates();
                }
                // Keep the bar's displayed title in sync with any title edit on the document.
                self.refresh_template_bar_title();
                self.template_bar.status = Some("Saved template".into());
                changed = true;
            }
        }
        changed
    }

    fn refresh_template_bar_title(&mut self) {
        if let Some((slug, _, is_shared)) = &self.template_bar.board {
            let title = self.store.document.meta.title.trim();
            let name = if title.is_empty() {
                slug.clone()
            } else {
                title.to_owned()
            };
            self.template_bar.board = Some((slug.clone(), name, *is_shared));
        }
    }

    fn sync_template_board(&mut self) -> bool {
        if self.template_bar.board_file == self.file {
            return false;
        }
        self.template_bar.board_file = self.file.clone();
        self.template_bar.status = None;
        self.template_bar.pending = None;
        self.template_bar.board = self.file.as_deref().and_then(|path| {
            if let Some(slug) = self.slug_of_user_board(path) {
                let title = self.store.document.meta.title.trim();
                let name = if title.is_empty() {
                    slug.clone()
                } else {
                    title.to_owned()
                };
                Some((slug, name, false))
            } else if let Some((_, slug)) = super::templates::shared::slug_of_shared_board(path) {
                let title = self.store.document.meta.title.trim();
                let name = if title.is_empty() {
                    slug.clone()
                } else {
                    title.to_owned()
                };
                Some((slug, name, true))
            } else {
                None
            }
        });
        true
    }
}

#[cfg(test)]
#[path = "template_ui_tests.rs"]
mod tests;
