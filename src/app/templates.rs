//! The templates library: native, editable starter drawings that ship with the app, and the
//! person's own templates saved from a selection or a whole drawing.
//!
//! A template is ordinary drawing elements. Inserting one pastes fresh copies (new ids, fresh
//! bindings and parents) centred on the pointer as one undo step, so a template already in the
//! drawing can be inserted again beside the first copy. Storage lives in `crate::templates`
//! (`<data dir>/templates/<slug>/`).
use super::{AppState, Modal, Tool};
use crate::assets::Assets;
use crate::scene::{Document, Element};
pub use crate::templates::{BUILTIN, builtin_elements};
use std::path::{Path, PathBuf};

/// A template the person saved, as listed in the library. Its elements are read back on insert.
#[derive(Clone, Debug, PartialEq)]
pub struct UserTemplate {
    pub slug: String,
    pub name: String,
    pub elements: usize,
}

/// Every saved user template in a folder, by name.
pub fn list_user(dir: &Path) -> Vec<UserTemplate> {
    crate::templates::list_in(dir)
        .into_iter()
        .filter(|t| !t.builtin)
        .map(|t| UserTemplate {
            slug: t.slug,
            name: t.name,
            elements: t.elements,
        })
        .collect()
}

/// Saves elements as a user template named `name`. Returns its slug.
pub fn save_user(
    dir: &Path,
    name: &str,
    elements: Vec<Element>,
    source: &Assets,
) -> Result<String, String> {
    if elements.is_empty() {
        return Err("Nothing to save as a template yet".into());
    }
    let mut doc = Document::default();
    doc.elements = elements;
    doc.embed_assets = true;
    doc = crate::persistence::embedded(&doc, &source.folders())?;
    let (slug, _) = crate::templates::create_from_document_in(dir, name, doc, None)?;
    Ok(slug)
}

impl AppState {
    pub(crate) fn template_folder(&self) -> PathBuf {
        self.template_dir
            .clone()
            .unwrap_or_else(crate::templates::templates_dir)
    }

    /// Re-reads the saved user templates. Called when the library opens and after a save.
    /// A recent template whose file is no longer in the folder is forgotten here,
    /// once, instead of being offered again on the blank canvas.
    pub fn refresh_user_templates(&mut self) {
        let dir = self.template_folder();
        self.user_templates = list_user(&dir);
        let known: std::collections::HashSet<String> =
            self.user_templates.iter().map(|t| t.slug.clone()).collect();
        self.prune_recent_templates(|entry| {
            entry.kind != "user" || known.contains(entry.key.as_str())
        });
    }

    /// If `path` is a user template board (`<root>/<slug>/board.rune-canvas.json` or legacy
    /// `<root>/<slug>.rune-canvas.json`), returns its slug.
    pub fn slug_of_user_board(&self, path: &Path) -> Option<String> {
        crate::templates::slug_of_board_in(&self.template_folder(), path)
    }

    /// Path to an existing user template board.
    pub fn user_template_board_path(&self, slug: &str) -> Result<PathBuf, String> {
        crate::templates::board_path_in(&self.template_folder(), slug)
    }

    /// Creates a blank user template board named `name`. Returns `(slug, board_path)`.
    pub fn create_user_template_board(&mut self, name: &str) -> Result<(String, PathBuf), String> {
        let dir = self.template_folder();
        let trimmed = name.trim();
        let title = if trimmed.is_empty() {
            "My template"
        } else {
            trimmed
        };
        let (slug, path) = crate::templates::create_in(&dir, title, None, None)?;
        self.refresh_user_templates();
        Ok((slug, path))
    }

    /// Duplicates any template (built-in or user) into a new user template
    /// named `"<name> copy"` and returns `(new_slug, board_path)`.
    pub fn duplicate_user_template_from(
        &mut self,
        name: &str,
        mut doc: Document,
        assets_dir: Option<&Path>,
    ) -> Result<(String, PathBuf), String> {
        let dir = self.template_folder();
        let copy_name: String = format!("{} copy", name.trim()).chars().take(60).collect();
        if let Some(assets_dir) = assets_dir {
            let collected = Assets::untitled();
            crate::templates::materialise_document_assets(&doc, Some(assets_dir), &collected)?;
            doc = crate::persistence::embedded(&doc, &collected.folders())?;
        } else {
            doc = crate::persistence::embedded(&doc, &[])?;
        }
        let (slug, path) =
            crate::templates::create_from_document_in(&dir, &copy_name, doc, None)?;
        self.refresh_user_templates();
        Ok((slug, path))
    }

    /// Deletes a user template by slug and removes it from recents.
    pub fn delete_user_template(&mut self, slug: &str) -> Result<(), String> {
        let dir = self.template_folder();
        crate::templates::delete_in(&dir, slug)?;
        self.prune_recent_template("user", slug, None);
        self.refresh_user_templates();
        Ok(())
    }

    /// Inserts elements centred on the pointer as one undo step, like a paste, and selects them.
    /// True when anything landed — that is what recording a recent template means.
    pub fn insert_template_elements(&mut self, elements: Vec<Element>) -> bool {
        if elements.is_empty()
            || self.gesture.is_some()
            || self.modal != Modal::CommandPalette && self.modal != Modal::None
        {
            return false;
        }
        let revision = self.store.revision;
        let at = self.cursor_world();
        self.paste_elements(elements, at);
        self.tool = Tool::Select;
        self.store.revision != revision
    }

    /// Inserts a built-in template by id.
    pub fn insert_builtin_template(&mut self, id: &str) {
        match builtin_elements(id) {
            Some(elements) => {
                if self.insert_template_elements(elements) {
                    let name = BUILTIN
                        .iter()
                        .find(|def| def.id == id)
                        .map(|def| def.name.to_owned())
                        .unwrap_or_else(|| id.to_owned());
                    self.record_recent_template(super::command_palette::RecentTemplate::builtin(
                        id, &name,
                    ));
                }
            }
            None => {
                self.prune_recent_template("builtin", id, None);
                self.error = Some(format!("No template named {id}"));
            }
        }
    }

    /// Loads a saved user template's document, display name, and optional legacy `.assets` folder.
    pub fn load_user_template(
        &self,
        slug: &str,
    ) -> Result<(Document, String, Option<PathBuf>), String> {
        crate::templates::load_document_in(&self.template_folder(), slug)
    }

    /// Inserts a saved user template by slug, bringing its pictures along (embedded or legacy folder).
    pub fn insert_user_template(&mut self, slug: &str) {
        let (document, name, assets_dir) = match self.load_user_template(slug) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.prune_recent_template("user", slug, None);
                self.error = Some(e);
                return;
            }
        };
        if let Err(e) = crate::templates::materialise_document_assets(
            &document,
            assets_dir.as_deref(),
            &self.assets,
        ) {
            self.prune_recent_template("user", slug, None);
            self.error = Some(e);
            return;
        }
        if self.insert_template_elements(document.elements) {
            self.record_recent_template(super::command_palette::RecentTemplate::user(slug, &name));
        }
    }

    /// Saves the selection (or the whole drawing when nothing is selected) as a user template.
    pub fn save_as_user_template(&mut self, name: &str) -> Result<String, String> {
        let dir = self.template_folder();
        let elements: Vec<Element> = if self.selected.is_empty() {
            self.store.document.elements.clone()
        } else {
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id))
                .cloned()
                .collect()
        };
        let slug = save_user(&dir, name, elements, &self.assets)?;
        self.refresh_user_templates();
        Ok(slug)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Author, Bindings};

    fn el(kind: &str, id: &str, label: &str, cx: f32, cy: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new(kind, cx, cy);
        e.id = id.to_owned();
        e.w = w;
        e.h = h;
        e.label = (!label.is_empty()).then(|| label.to_owned());
        e.author = Some(Author::User);
        e
    }

    fn arrow(id: &str, from: &str, to: &str, points: Vec<[f32; 2]>) -> Element {
        let mut e = Element::new("arrow", 210.0, 100.0);
        e.id = id.to_owned();
        e.w = 100.0;
        e.h = 1.0;
        e.points = points;
        e.bindings = Some(Bindings {
            start_id: Some(from.to_owned()),
            end_id: Some(to.to_owned()),
            ..Bindings::default()
        });
        e.author = Some(Author::User);
        e
    }

    #[test]
    fn every_builtin_template_builds_a_valid_editable_drawing() {
        assert!(BUILTIN.len() >= 6, "the library ships usable starters");
        for def in BUILTIN {
            let elements = (def.build)();
            assert!(!elements.is_empty(), "{} builds something", def.id);
            let ids: Vec<&str> = elements.iter().map(|e| e.id.as_str()).collect();
            let mut deduped = ids.clone();
            deduped.sort();
            deduped.dedup();
            assert_eq!(ids.len(), deduped.len(), "{} has unique local ids", def.id);
            let doc = Document {
                elements,
                ..Default::default()
            };
            doc.validate()
                .unwrap_or_else(|e| panic!("{} is not a valid drawing: {e}", def.id));
            assert!(builtin_elements(def.id).is_some());
        }
        assert!(builtin_elements("nope").is_none());
    }

    #[test]
    fn a_saved_template_round_trips_and_keeps_its_links() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-templates-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let source = Assets::untitled();
        let mut a = el("rect", "one", "First", 100.0, 100.0, 120.0, 60.0);
        let mut b = el("rect", "two", "Second", 320.0, 100.0, 120.0, 60.0);
        b.parent = Some("one".to_owned());
        let link = arrow("link", "one", "two", vec![[160.0, 100.0], [260.0, 100.0]]);
        let slug = save_user(&dir, "My starter", vec![a.clone(), b, link], &source).expect("saves");
        assert_eq!(slug, "my-starter");
        let listed = list_user(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "My starter");
        assert_eq!(listed[0].elements, 3);
        let (loaded, name, _) =
            crate::templates::load_document_in(&dir, &slug).expect("loads back");
        assert_eq!(name, "My starter");
        assert_eq!(loaded.elements.len(), 3);
        let first = &loaded.elements[0];
        let second = &loaded.elements[1];
        assert_eq!(
            second.parent.as_deref(),
            Some(first.id.as_str()),
            "links follow element ids"
        );
        a.id = "mutated".into();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_selection_saves_nothing() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-templates-empty-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let source = Assets::untitled();
        assert!(save_user(&dir, "Nothing", Vec::new(), &source).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_deleted_user_template_leaves_the_recents() {
        use crate::app::command_palette::RecentTemplate;
        let dir = std::env::temp_dir().join(format!(
            "crtalo-templates-recents-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let mut s = crate::app::tests::state();
        s.template_dir = Some(dir.clone());
        s.command_palette.recent_templates = vec![
            RecentTemplate::user("gone", "Gone"),
            RecentTemplate::builtin("flowchart", "Flowchart"),
        ];
        // A failed insert (the file is not there) forgets the entry at once.
        s.insert_user_template("gone");
        assert!(s.error.is_some());
        assert_eq!(
            s.command_palette.recent_templates,
            vec![RecentTemplate::builtin("flowchart", "Flowchart")]
        );

        // So does a library refresh after the file was deleted by hand.
        let source = Assets::untitled();
        save_user(
            &dir,
            "Mine",
            vec![el("rect", "one", "Mine", 0.0, 0.0, 10.0, 10.0)],
            &source,
        )
        .expect("mine saved");
        s.command_palette.recent_templates = vec![
            RecentTemplate::user("mine", "Mine"),
            RecentTemplate::user("deleted", "Deleted"),
            RecentTemplate::builtin("flowchart", "Flowchart"),
        ];
        s.refresh_user_templates();
        let keys: Vec<&str> = s
            .command_palette
            .recent_templates
            .iter()
            .map(|e| e.key.as_str())
            .collect();
        assert_eq!(keys, vec!["mine", "flowchart"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
