//! The templates library: native, editable starter drawings that ship with the app, and the
//! person's own templates saved from a selection or a whole drawing.
//!
//! A template is ordinary drawing elements. Inserting one pastes fresh copies (new ids, fresh
//! bindings and parents) centred on the pointer as one undo step, exactly like a stamp, so a
//! template already in the drawing can be inserted again beside the first copy. User templates
//! are kept as small drawing files in the templates folder of the app data folder, in the same
//! format and with the same care as stamps, in their own folder so the two lists stay separate.
use super::{AppState, Modal, Tool};
use crate::assets::Assets;
use crate::scene::{Author, Bindings, Element, MarkdownData};
use std::path::{Path, PathBuf};

/// Project-shared templates, in the project's own .crtalo/templates folder.
pub mod shared;
pub use shared::SharedTemplate;

/// One built-in starter: a name, a line saying what it is for, and a builder.
pub struct TemplateDef {
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    pub category: &'static str,
    pub build: fn() -> Vec<Element>,
}

/// A template the person saved, as listed in the library. Its elements are read back on insert.
#[derive(Clone, Debug, PartialEq)]
pub struct UserTemplate {
    pub slug: String,
    pub name: String,
    pub elements: usize,
}

/// The folder user templates are kept in. CRTALO_TEMPLATE_DIR names another folder, for demos
/// and tests; otherwise it sits beside the stamps folder in the app data folder.
pub fn user_dir() -> Option<PathBuf> {
    std::env::var_os("CRTALO_TEMPLATE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            crate::paths::try_current()
                .ok()
                .map(|dirs| dirs.data.join("templates"))
        })
}

/// Every saved user template in a folder, by name.
pub fn list_user(dir: &Path) -> Vec<UserTemplate> {
    crate::stamps::list(dir)
        .into_iter()
        .map(|stamp| UserTemplate {
            slug: stamp.slug,
            name: stamp.name,
            elements: stamp.document.elements.len(),
        })
        .collect()
}

/// Saves elements as a user template named name. Returns its slug.
pub fn save_user(
    dir: &Path,
    name: &str,
    elements: Vec<Element>,
    source: &Assets,
) -> Result<String, String> {
    crate::stamps::save(dir, name, elements, &source.folders(), None)
}

/// The elements of a built-in template, or of a saved one by slug.
pub fn builtin_elements(id: &str) -> Option<Vec<Element>> {
    BUILTIN.iter().find(|t| t.id == id).map(|t| (t.build)())
}

/// A labelled element centred at (cx, cy), with a template-local id that insert remaps.
fn el(kind: &str, id: &str, label: &str, cx: f32, cy: f32, w: f32, h: f32) -> Element {
    let mut e = Element::new(kind, cx, cy);
    e.id = id.to_owned();
    e.w = w;
    e.h = h;
    e.label = (!label.is_empty()).then(|| label.to_owned());
    e.author = Some(Author::User);
    e
}

/// A bound arrow between the centres of two template elements, through the given points.
fn arrow(id: &str, from: &str, to: &str, points: Vec<[f32; 2]>) -> Element {
    let (mut left, mut top, mut right, mut bottom) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for [x, y] in &points {
        left = left.min(*x);
        top = top.min(*y);
        right = right.max(*x);
        bottom = bottom.max(*y);
    }
    let mut e = Element::new("arrow", (left + right) / 2.0, (top + bottom) / 2.0);
    e.id = id.to_owned();
    e.w = (right - left).max(1.0);
    e.h = (bottom - top).max(1.0);
    e.points = points;
    e.bindings = Some(Bindings {
        start_id: Some(from.to_owned()),
        end_id: Some(to.to_owned()),
        ..Bindings::default()
    });
    e.author = Some(Author::User);
    e
}

fn flowchart() -> Vec<Element> {
    vec![
        el("ellipse", "t-start", "Start", 0.0, -280.0, 170.0, 64.0),
        el("rect", "t-step", "Process step", 0.0, -150.0, 230.0, 64.0),
        el("diamond", "t-decide", "Decision?", 0.0, -10.0, 200.0, 110.0),
        el("rect", "t-other", "Other path", 300.0, -10.0, 200.0, 64.0),
        el("ellipse", "t-end", "End", 0.0, 150.0, 170.0, 64.0),
        arrow(
            "t-a1",
            "t-start",
            "t-step",
            vec![[0.0, -248.0], [0.0, -182.0]],
        ),
        arrow(
            "t-a2",
            "t-step",
            "t-decide",
            vec![[0.0, -118.0], [0.0, -65.0]],
        ),
        arrow("t-a3", "t-decide", "t-end", vec![[0.0, 45.0], [0.0, 118.0]]),
        arrow(
            "t-a4",
            "t-decide",
            "t-other",
            vec![[100.0, -10.0], [200.0, -10.0]],
        ),
        arrow(
            "t-a5",
            "t-other",
            "t-end",
            vec![[300.0, 22.0], [300.0, 118.0], [88.0, 150.0]],
        ),
    ]
}

fn swimlanes() -> Vec<Element> {
    let mut out = Vec::new();
    for (i, label) in ["Requester", "Team", "Reviewer"].iter().enumerate() {
        let y = -170.0 + i as f32 * 170.0;
        let mut lane =
            crate::architecture::lane(0.0, y, crate::scene::LaneOrientation::Horizontal, label);
        lane.id = format!("t-lane{i}");
        lane.w = 760.0;
        lane.author = Some(Author::User);
        out.push(lane);
    }
    let mut step = el(
        "rect",
        "t-swim-step",
        "First step",
        -220.0,
        -170.0,
        200.0,
        60.0,
    );
    step.parent = Some("t-lane0".to_owned());
    out.push(step);
    out.push(arrow(
        "t-swim-a",
        "t-swim-step",
        "t-lane1",
        vec![[-120.0, -140.0], [-120.0, -30.0]],
    ));
    out
}

fn erd() -> Vec<Element> {
    use crate::architecture::Field;
    let fields = [
        Field {
            name: "id".into(),
            field_type: "uuid".into(),
            key: "PK".into(),
            ..Default::default()
        },
        Field {
            name: "name".into(),
            field_type: "text".into(),
            key: "".into(),
            ..Default::default()
        },
        Field {
            name: "created_at".into(),
            field_type: "timestamp".into(),
            key: "".into(),
            ..Default::default()
        },
    ];
    match crate::architecture::erd("entity", &fields, 0.0, 0.0) {
        Ok(mut e) => {
            e.id = "t-erd".to_owned();
            e.author = Some(Author::User);
            vec![e]
        }
        Err(_) => Vec::new(),
    }
}

fn kanban() -> Vec<Element> {
    let mut out = Vec::new();
    for (i, (title, cards)) in [
        ("To do", vec!["First card", "Second card"]),
        ("Doing", vec!["Work in progress"]),
        ("Done", vec!["Finished thing"]),
    ]
    .iter()
    .enumerate()
    {
        let x = -260.0 + i as f32 * 260.0;
        out.push(el(
            "rect",
            &format!("t-col{i}"),
            title,
            x,
            0.0,
            230.0,
            440.0,
        ));
        for (j, card) in cards.iter().enumerate() {
            let mut sticky = el(
                "sticky",
                &format!("t-card{i}-{j}"),
                card,
                x,
                -150.0 + j as f32 * 170.0,
                190.0,
                140.0,
            );
            sticky.parent = Some(format!("t-col{i}"));
            out.push(sticky);
        }
    }
    out
}

fn meeting() -> Vec<Element> {
    let mut note = el("markdown", "t-notes", "", -190.0, 0.0, 420.0, 340.0);
    note.markdown = Some(MarkdownData {
        text: "# Meeting title\n\n- Goal:\n- Decisions:\n- Notes:\n".to_owned(),
        plain: false,
    });
    vec![
        el(
            "text",
            "t-meet-title",
            "Meeting notes",
            -190.0,
            -220.0,
            300.0,
            40.0,
        ),
        note,
        el(
            "sticky",
            "t-act-1",
            "Action: someone — by when?",
            240.0,
            -120.0,
            200.0,
            150.0,
        ),
        el(
            "sticky",
            "t-act-2",
            "Action: someone — by when?",
            240.0,
            60.0,
            200.0,
            150.0,
        ),
    ]
}

fn roadmap() -> Vec<Element> {
    let phases = [
        ("Now", -390.0),
        ("Next", -130.0),
        ("Later", 130.0),
        ("Future", 390.0),
    ];
    let mut out = Vec::new();
    out.push(el(
        "text",
        "t-road-title",
        "Roadmap",
        0.0,
        -170.0,
        300.0,
        40.0,
    ));
    for (i, (label, x)) in phases.iter().enumerate() {
        out.push(el(
            "rect",
            &format!("t-phase{i}"),
            label,
            *x,
            0.0,
            220.0,
            110.0,
        ));
        out.push(el(
            "diamond",
            &format!("t-mile{i}"),
            "Milestone",
            *x,
            140.0,
            150.0,
            76.0,
        ));
    }
    for i in 0..phases.len() - 1 {
        let x1 = phases[i].1 + 110.0;
        let x2 = phases[i + 1].1 - 110.0;
        out.push(arrow(
            &format!("t-road-a{i}"),
            &format!("t-phase{i}"),
            &format!("t-phase{}", i + 1),
            vec![[x1, 0.0], [x2, 0.0]],
        ));
    }
    out
}

fn wireframe() -> Vec<Element> {
    vec![
        el("ui_navbar", "t-nav", "Navigation", 0.0, -210.0, 560.0, 64.0),
        el("ui_card", "t-card", "Card title", 0.0, 20.0, 480.0, 260.0),
        el(
            "ui_input",
            "t-input",
            "Enter text…",
            0.0,
            -30.0,
            300.0,
            46.0,
        ),
        el("ui_button", "t-button", "Continue", 0.0, 60.0, 180.0, 44.0),
    ]
}

fn storyboard() -> Vec<Element> {
    let mut out = Vec::new();
    out.push(el(
        "text",
        "t-story-title",
        "Storyboard",
        0.0,
        -200.0,
        320.0,
        40.0,
    ));
    for i in 0..3 {
        let x = -360.0 + i as f32 * 360.0;
        out.push(el(
            "frame",
            &format!("t-frame{i}"),
            &format!("Scene {}", i + 1),
            x,
            -20.0,
            320.0,
            210.0,
        ));
        out.push(el(
            "sticky",
            &format!("t-shot{i}"),
            "What happens here?",
            x,
            170.0,
            240.0,
            120.0,
        ));
    }
    out
}

/// The built-in starters, in library order.
pub const BUILTIN: &[TemplateDef] = &[
    TemplateDef {
        id: "flowchart",
        name: "Flowchart",
        blurb: "Start, steps, a decision and two paths",
        category: "Diagram",
        build: flowchart,
    },
    TemplateDef {
        id: "swimlanes",
        name: "Swimlanes",
        blurb: "Three horizontal lanes with a first step",
        category: "Diagram",
        build: swimlanes,
    },
    TemplateDef {
        id: "erd",
        name: "ERD table",
        blurb: "An entity with key and text fields",
        category: "Diagram",
        build: erd,
    },
    TemplateDef {
        id: "kanban",
        name: "Kanban board",
        blurb: "To do, Doing and Done columns with cards",
        category: "Planning",
        build: kanban,
    },
    TemplateDef {
        id: "roadmap",
        name: "Roadmap",
        blurb: "Now to Future phases with milestones",
        category: "Planning",
        build: roadmap,
    },
    TemplateDef {
        id: "meeting",
        name: "Meeting notes",
        blurb: "Agenda note with two action stickies",
        category: "Notes",
        build: meeting,
    },
    TemplateDef {
        id: "wireframe",
        name: "UI wireframe",
        blurb: "Navbar, card, input and button to rearrange",
        category: "Sketch",
        build: wireframe,
    },
    TemplateDef {
        id: "storyboard",
        name: "Storyboard",
        blurb: "Three frames for a presentation or video",
        category: "Sketch",
        build: storyboard,
    },
];

impl AppState {
    pub(crate) fn template_folder(&self) -> Option<PathBuf> {
        self.template_dir.clone().or_else(user_dir)
    }

    /// Re-reads the saved user templates. Called when the library opens and after a save.
    /// A recent template whose file is no longer in the folder is forgotten here,
    /// once, instead of being offered again on the blank canvas.
    pub fn refresh_user_templates(&mut self) {
        let Some(dir) = self.template_folder() else {
            self.user_templates = Vec::new();
            return;
        };
        self.user_templates = list_user(&dir);
        let known: std::collections::HashSet<String> =
            self.user_templates.iter().map(|t| t.slug.clone()).collect();
        self.prune_recent_templates(|entry| {
            entry.kind != "user" || known.contains(entry.key.as_str())
        });
    }

    /// If `path` is a user template board `<template_folder>/<slug>.rune-canvas.json`,
    /// returns its slug.
    pub fn slug_of_user_board(&self, path: &Path) -> Option<String> {
        let dir = self.template_folder()?;
        let parent = path.parent()?;
        let canonical_dir = std::fs::canonicalize(&dir).unwrap_or(dir);
        let canonical_parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        if canonical_parent != canonical_dir {
            return None;
        }
        let name = path.file_name()?.to_str()?;
        let slug = name.strip_suffix(".rune-canvas.json")?;
        (!slug.is_empty()
            && slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
        .then(|| slug.to_owned())
    }

    /// Path to an existing user template board.
    pub fn user_template_board_path(&self, slug: &str) -> Result<PathBuf, String> {
        let Some(dir) = self.template_folder() else {
            return Err("No folder to keep templates in".into());
        };
        let path = dir.join(format!("{slug}.rune-canvas.json"));
        if !path.is_file() {
            return Err(format!("No template named “{slug}”"));
        }
        Ok(path)
    }

    /// Creates a blank user template board named `name`. Returns `(slug, board_path)`.
    pub fn create_user_template_board(&mut self, name: &str) -> Result<(String, PathBuf), String> {
        crate::migrate::write_allowed()?;
        let Some(dir) = self.template_folder() else {
            return Err("No folder to keep templates in".into());
        };
        let trimmed = name.trim();
        let title = if trimmed.is_empty() {
            "My template".to_owned()
        } else {
            trimmed.chars().take(80).collect()
        };
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Cannot make the templates folder: {e}"))?;
        let base = crate::stamps::slug_of(&title);
        let mut slug = base.clone();
        let mut n = 2u32;
        while dir.join(format!("{slug}.rune-canvas.json")).exists()
            || crate::stamps::assets_folder(&dir, &slug).exists()
        {
            slug = format!("{base}-{n}");
            n += 1;
        }
        let mut doc = crate::scene::Document::default();
        doc.meta.title = title;
        doc.embed_assets = true;
        let path = dir.join(format!("{slug}.rune-canvas.json"));
        let bytes = crate::persistence::document_bytes(&doc)?;
        crate::persistence::atomic_write(&path, &bytes)?;
        self.refresh_user_templates();
        Ok((slug, path))
    }

    /// Duplicates any template (built-in, user, or shared) into a new user template
    /// named `"<name> copy"` and returns `(new_slug, board_path)`.
    pub fn duplicate_user_template_from(
        &mut self,
        name: &str,
        mut doc: crate::scene::Document,
        assets_dir: Option<&Path>,
    ) -> Result<(String, PathBuf), String> {
        crate::migrate::write_allowed()?;
        let Some(dir) = self.template_folder() else {
            return Err("No folder to keep templates in".into());
        };
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Cannot make the templates folder: {e}"))?;
        let copy_name: String = format!("{} copy", name.trim()).chars().take(80).collect();
        let base = crate::stamps::slug_of(&copy_name);
        let mut slug = base.clone();
        let mut n = 2u32;
        while dir.join(format!("{slug}.rune-canvas.json")).exists()
            || crate::stamps::assets_folder(&dir, &slug).exists()
        {
            slug = format!("{base}-{n}");
            n += 1;
        }
        doc.meta.title = copy_name;
        doc.meta.stamp = None;
        doc.meta.lineage = None;
        doc.embed_assets = true;
        if let Some(assets_dir) = assets_dir {
            let collected = Assets::untitled();
            shared::materialise_document_assets(&doc, Some(assets_dir), &collected)?;
            doc = crate::persistence::embedded(&doc, &collected.folders())?;
        } else {
            doc = crate::persistence::embedded(&doc, &[])?;
        }
        let path = dir.join(format!("{slug}.rune-canvas.json"));
        let bytes = crate::persistence::document_bytes(&doc)?;
        crate::persistence::atomic_write(&path, &bytes)?;
        self.refresh_user_templates();
        Ok((slug, path))
    }

    /// Deletes a user template by slug and removes it from recents.
    pub fn delete_user_template(&mut self, slug: &str) -> Result<(), String> {
        let Some(dir) = self.template_folder() else {
            return Err("No folder to keep templates in".into());
        };
        crate::stamps::delete(&dir, slug)?;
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

    /// Loads a saved user template's document and its sibling assets folder.
    pub fn load_user_template(&self, slug: &str) -> Result<(crate::scene::Document, String, PathBuf), String> {
        let Some(dir) = self.template_folder() else {
            return Err("No folder to keep templates in".into());
        };
        let stamp = crate::stamps::load(&dir, slug)?;
        let assets_dir = crate::stamps::assets_folder(&dir, slug);
        Ok((stamp.document, stamp.name, assets_dir))
    }

    /// Inserts a saved user template by slug, bringing its pictures along (embedded or sibling folder).
    pub fn insert_user_template(&mut self, slug: &str) {
        let (document, name, assets_dir) = match self.load_user_template(slug) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.prune_recent_template("user", slug, None);
                self.error = Some(e);
                return;
            }
        };
        if let Err(e) = shared::materialise_document_assets(&document, Some(&assets_dir), &self.assets) {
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
        let Some(dir) = self.template_folder() else {
            return Err("No folder to keep templates in".into());
        };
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
    use crate::scene::Document;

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
        let loaded = crate::stamps::load(&dir, &slug).expect("loads back");
        assert_eq!(loaded.document.elements.len(), 3);
        let first = &loaded.document.elements[0];
        let second = &loaded.document.elements[1];
        assert_eq!(
            second.parent.as_deref(),
            Some(first.id.as_str()),
            "links follow the fresh ids"
        );
        assert_ne!(first.id, "one");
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
        // A failed insert (the file is not there) forgests the entry at once.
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
