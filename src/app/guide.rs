//! The first-run welcome and the guided tour of the real controls.
//!
//! The tour is not a slide show: every step names keyed controls that the window actually
//! lays out (`tool-pen`, `tool-rect`, `open-ai`, `file-menu-trigger`), and the view
//! spotlights them from `Cx::window_layout`. Someone can use the real toolbar and draw on the
//! real canvas while it is open; the overlay never puts a scrim over the target.
//!
//! Onboarding state is kept in `onboarding.json` in Crtalo's config folder and only ever
//! writes that file. Nothing here touches settings, models, MCP or the drawing itself.
use super::document::app_data;
use super::{AppState, Modal, Tool};
use crate::ai::Settings;
use crate::app::hand;
use crate::stamps;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The onboarding file format this build understands. A newer file is left untouched.
pub const VERSION: u32 = 1;

/// What the person has to do for a tour step to count as tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    /// Select the Pen and make a mark with it.
    Pen,
    /// Any new element or mark committed on the canvas.
    Mark,
    /// A look-only step.
    None,
}

/// One stop on the tour. `targets` are real element keys, in preference order; a target the
/// responsive toolbar hid is skipped and the step becomes optional.
#[derive(Clone, Copy)]
pub struct Step {
    pub title: &'static str,
    pub body: &'static str,
    pub targets: &'static [&'static str],
    pub requirement: Requirement,
}

// The Files tutorial starts here and shares the final stops of the welcome tour.
const FILE_BAR: Step = Step {
    title: "One bar for your drawings",
    body: "File shares the bar with numbered drawings. The name below belongs to the active canvas.",
    targets: &["chrome-brand"],
    requirement: Requirement::None,
};

pub const STEPS: &[Step] = &[
    Step {
        title: "Draw with Pen",
        body: "Click Pen (D) and sketch anywhere on the canvas.",
        targets: &["tool-pen"],
        requirement: Requirement::Pen,
    },
    Step {
        title: "Add shapes & arrows",
        body: "Pick Rectangle (R) or Arrow (A) and drag one out to build diagrams.",
        targets: &["tool-rect", "tool-arrow"],
        requirement: Requirement::Mark,
    },
    Step {
        title: "Insert diagrams & cards",
        body: "Open Insert to drop in swimlanes, ERD tables, charts, timelines, code cards, or images.",
        targets: &["diagram-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Layers & Scenes",
        body: "Open Layers to reorder or group elements — and switch on Scenes to organize slides.",
        targets: &["layers-toggle"],
        requirement: Requirement::None,
    },
    Step {
        title: "Frame a Scene",
        body: "Use the Scene tool to frame parts of your canvas for presentations and camera-tracked replays.",
        targets: &["tool-scene", "layers-toggle"],
        requirement: Requirement::None,
    },
    Step {
        title: "Ask AI",
        body: "Ask AI (Ctrl+K) draws, diagrams, annotates or tidies. Select or mark a region to limit where it works.",
        targets: &["open-ai"],
        requirement: Requirement::None,
    },
    Step {
        title: "Share live",
        body: "Click Share to copy a link; whoever opens it draws on this drawing with you.",
        targets: &["share-toggle"],
        requirement: Requirement::None,
    },
    Step {
        title: "Settings",
        body: "Unlike the AI panel, Settings (⚙) configures app preferences: theme, AI model, and OpenCode.",
        targets: &["settings"],
        requirement: Requirement::None,
    },
    Step {
        title: "Help & Tutorial library",
        body: "Click ? for keyboard shortcuts, the visual Tutorial library, or to replay this tour.",
        targets: &["help"],
        requirement: Requirement::None,
    },
    FILE_BAR,
    Step {
        title: "Open another drawing",
        body: "Click + or press Ctrl+O to open another drawing here. Each drawing keeps its edits, undo history and zoom.",
        targets: &["image-open"],
        requirement: Requirement::None,
    },
    Step {
        title: "Switch by number",
        body: "Click a number or press Ctrl+1–9 to jump. Ctrl+Tab goes forward and Ctrl+Shift+Tab goes back.",
        targets: &["image-pill-1"],
        requirement: Requirement::None,
    },
    Step {
        title: "Browse by thumbnail",
        body: "Use the sidebar button beside File to show or hide Open images. Pick a thumbnail to switch without saving.",
        targets: &["image-row-1", "images-toggle"],
        requirement: Requirement::None,
    },
    Step {
        title: "Keep unsaved edits",
        body: "A dot means unsaved edits. Close with × in the sidebar or Ctrl+W, then choose Save, Discard or Cancel.",
        targets: &["image-close-1", "image-pill-1"],
        requirement: Requirement::None,
    },
    Step {
        title: "Save & export",
        body: "Ctrl+S saves the active drawing. Use File to save as or export PNG, SVG, PDF and replay videos.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
];

/// The tour's place: which step, which ones were tried, and the revision each started from.
#[derive(Clone, Debug, PartialEq)]
pub struct Tour {
    pub first: usize,
    pub step: usize,
    done: [bool; STEPS.len()],
    entry_revision: [u64; STEPS.len()],
    entry_elements: [usize; STEPS.len()],
}

impl Tour {
    fn new(revision: u64, elements: usize) -> Self {
        let mut tour = Self {
            first: 0,
            step: 0,
            done: [false; STEPS.len()],
            entry_revision: [u64::MAX; STEPS.len()],
            entry_elements: [usize::MAX; STEPS.len()],
        };
        tour.enter(0, revision, elements);
        tour
    }

    fn enter(&mut self, step: usize, revision: u64, elements: usize) {
        if step < STEPS.len() && self.entry_revision[step] == u64::MAX {
            self.entry_revision[step] = revision;
            self.entry_elements[step] = elements;
            self.done[step] = STEPS[step].requirement == Requirement::None;
        }
    }

    pub fn is_done(&self, step: usize) -> bool {
        self.done.get(step).copied().unwrap_or(false)
    }

    fn mark(&mut self, step: usize) {
        if let Some(done) = self.done.get_mut(step) {
            *done = true;
        }
    }

    fn baseline(&self, step: usize) -> (u64, usize) {
        (
            self.entry_revision.get(step).copied().unwrap_or(0),
            self.entry_elements.get(step).copied().unwrap_or(0),
        )
    }
}

/// What a fresh start knows about the person. Missing settings alone is not evidence of a new
/// user: a settings folder, recents, a taught hand, saved stamps or a recovery copy all count.
#[derive(Clone, Debug, Default)]
pub struct EvidencePaths {
    pub config_dir: Option<PathBuf>,
    pub settings: Option<PathBuf>,
    pub recents: Option<PathBuf>,
    pub hand: Option<PathBuf>,
    pub stamps: Option<PathBuf>,
}

impl EvidencePaths {
    /// The paths this run would use. `recents` is the already-resolved recent list, so an
    /// CRTALO_RECENT_FILE override is honoured.
    pub fn current(recents: Option<&Path>) -> Self {
        let config_dir = config_dir();
        Self {
            settings: Some(Settings::path()),
            recents: recents
                .map(Path::to_path_buf)
                .or_else(|| Some(app_data().join("recent.json"))),
            hand: hand::default_path(),
            stamps: stamps::dir(),
            config_dir,
        }
    }
}

fn dir_has_entries(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}

/// Whether anything on disk says this person has used Crtalo before.
pub fn has_existing_user_evidence(paths: &EvidencePaths) -> bool {
    let exists = |path: &Option<PathBuf>| path.as_deref().is_some_and(Path::exists);
    paths
        .config_dir
        .as_deref()
        .is_some_and(|p| p.exists() || dir_has_entries(p))
        || exists(&paths.settings)
        || exists(&paths.recents)
        || exists(&paths.hand)
        || paths.stamps.as_deref().is_some_and(dir_has_entries)
}

/// Everything the first-run decision needs. Kept plain so the policy can be tested without a
/// window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartupFacts {
    /// `--snap`, `--script`, `--video`, `--window-script`, `--replay`, `--headless-document`,
    /// any Rune headless run, `--canvas-only`, and so on.
    pub scripted: bool,
    /// A test process must never be prompted or shown a welcome.
    pub testing: bool,
    /// A drawing was opened on the command line.
    pub file_open: bool,
    /// The untitled drawing already has content.
    pub has_elements: bool,
    /// A recovery copy is waiting for a decision.
    pub recovery: bool,
    /// The person has used Crtalo before.
    pub evidence: bool,
    /// The welcome was already shown once.
    pub welcome_seen: bool,
    /// The onboarding file came from a newer build that this one must not overwrite.
    pub foreign_state: bool,
}

/// A welcome is automatic only for a genuinely blank first start. Existing work, recovery and
/// any scripted invocation win; the explicit Help/Settings entry keeps working regardless.
pub fn should_show_welcome(f: &StartupFacts) -> bool {
    !f.scripted
        && !f.testing
        && !f.file_open
        && !f.has_elements
        && !f.recovery
        && !f.evidence
        && !f.welcome_seen
        && !f.foreign_state
}

/// The command-line mode the app is in. A flag that only changes the drawing's size is not
/// scripted; anything that drives the window, renders offscreen or opens a file is.
pub fn scripted_invocation(args: &[String]) -> bool {
    const FLAGS: &[&str] = &[
        "--snap",
        "--tree",
        "--video",
        "--script",
        "--trace",
        "--strip",
        "--html",
        "--frames",
        "--out",
        "--window-script",
        "--replay",
        "--headless-document",
        "--playground",
        "--export",
        "--canvas-only",
        "--serve",
    ];
    args.iter().any(|arg| {
        FLAGS.iter().any(|flag| {
            arg == flag
                || arg
                    .strip_prefix(flag)
                    .is_some_and(|rest| rest.starts_with('='))
        })
    })
}

/// Whether the command line asked for a document, even one that failed to load. A request is
/// existing business, not a first run.
pub fn requests_document(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(arg.as_str(), "--file" | "--headless-document" | "--join")
            || arg.starts_with("--file=")
            || arg.starts_with("--headless-document=")
            || arg.starts_with("--join=")
            || crate::collab::looks_like_share_link(arg)
    })
}

/// The on-disk record. New fields get defaults, and the version guards a file written by a
/// newer build.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub version: u32,
    pub welcome_seen: bool,
    pub tour_completed: bool,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            version: VERSION,
            welcome_seen: false,
            tour_completed: false,
        }
    }
}

impl Record {
    /// Reads `path`. The bool is true for a file from a newer build, which is read but never
    /// rewritten.
    pub fn read(path: &Path) -> (Self, bool) {
        let Ok(bytes) = std::fs::read(path) else {
            return (Self::default(), false);
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(record) if record.version > VERSION => (record, true),
            Ok(record) => (record, false),
            Err(_) => (Self::default(), false),
        }
    }

    /// Writes `path` atomically, creating its folder. Only this record's fields are written.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("Onboarding state has no folder")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temp = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, path).map_err(|e| e.to_string())
    }
}

/// Crtalo's config folder, or `None` when no home folder can be found. Onboarding is then not
/// saved, rather than being written to a guessed place.
pub fn config_dir() -> Option<PathBuf> {
    crate::paths::try_current().ok().map(|dirs| dirs.config)
}

/// Where onboarding state is kept. `CRTALO_ONBOARDING_FILE` is for scratch runs and demos;
/// scripted runs never pass `persist`.
pub fn state_path() -> Option<PathBuf> {
    std::env::var_os("CRTALO_ONBOARDING_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| config_dir().map(|dir| dir.join("onboarding.json")))
}

/// The window's onboarding state, separate from the drawing and never part of an export.
#[derive(Clone, Debug)]
pub struct Guide {
    pub tour: Option<Tour>,
    /// The welcome was shown (or skipped) once; it will not open by itself again.
    pub welcome_seen: bool,
    /// The whole tour was finished at least once.
    pub tour_completed: bool,
    /// This invocation is a snapshot, script, replay, headless or test run.
    pub scripted: bool,
    /// A drawing was opened or the untitled canvas is not blank.
    pub existing_work: bool,
    /// Files on disk show a returning user.
    pub evidence: bool,
    /// A newer build wrote the state file; never overwrite it.
    foreign_state: bool,
    /// Unit-test helper state (a test process must not auto-open a welcome).
    pub(crate) testing: bool,
    path: Option<PathBuf>,
}

impl Default for Guide {
    fn default() -> Self {
        Self {
            tour: None,
            welcome_seen: false,
            tour_completed: false,
            scripted: false,
            existing_work: false,
            evidence: false,
            foreign_state: false,
            testing: true,
            path: None,
        }
    }
}

impl Guide {
    /// Reads state for a real window. `persist` is false for every scripted or headless run.
    pub fn start(scripted: bool, existing_work: bool, evidence: bool, persist: bool) -> Self {
        let path = (!scripted && persist).then(state_path).flatten();
        let (record, foreign_state) = path
            .as_deref()
            .map(Record::read)
            .unwrap_or((Record::default(), false));
        Self {
            tour: None,
            welcome_seen: record.welcome_seen,
            tour_completed: record.tour_completed,
            scripted,
            existing_work,
            evidence,
            foreign_state,
            // A unit-test process must not pop a welcome if it builds a real AppState.
            testing: cfg!(test),
            path,
        }
    }

    /// The label of the Help/Settings entry. Named apart from "Tutorial library", which is a
    /// different thing entirely.
    pub fn tutorial_label(&self) -> &'static str {
        if self.tour_completed {
            "Replay guided tour"
        } else {
            "Guided tour"
        }
    }

    pub fn current_step(&self) -> Option<&'static Step> {
        self.tour.as_ref().and_then(|tour| STEPS.get(tour.step))
    }

    fn save(&mut self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        if self.foreign_state {
            return;
        }
        let record = Record {
            version: VERSION,
            welcome_seen: self.welcome_seen,
            tour_completed: self.tour_completed,
        };
        let _ = record.write(path);
    }
}

impl AppState {
    /// Opens the welcome after recovery detection has run, and only for a blank first start.
    pub fn auto_welcome(&mut self) {
        let facts = StartupFacts {
            scripted: self.guide.scripted,
            testing: self.guide.testing,
            file_open: self.file.is_some(),
            has_elements: self.guide.existing_work || !self.store.document.elements.is_empty(),
            recovery: self.recovery.offer.is_some(),
            evidence: self.guide.evidence,
            welcome_seen: self.guide.welcome_seen,
            foreign_state: self.guide.foreign_state,
        };
        let quiet = self.modal != Modal::None
            || self.snapshot_only
            || self.canvas_only
            || self.headless != crate::app::headless::Headless::default();
        if quiet || !should_show_welcome(&facts) {
            return;
        }
        self.modal = Modal::Welcome;
        self.guide.welcome_seen = true;
        self.guide.save();
    }

    /// The welcome's primary action: close it and start the hands-on tour.
    pub fn welcome_start(&mut self) {
        self.guide.welcome_seen = true;
        self.guide.save();
        self.start_tour();
    }

    /// The welcome's quiet way out. It never opens by itself again.
    pub fn welcome_skip(&mut self) {
        self.modal = Modal::None;
        self.guide.welcome_seen = true;
        self.guide.save();
    }

    /// Starts or restarts the tour. It never edits the drawing and never opens another dialog
    /// over the canvas.
    pub fn start_tour(&mut self) {
        self.modal = Modal::None;
        self.popover = None;
        self.context_menu = None;
        self.prompt.focused = false;
        self.guide.tour = Some(Tour::new(
            self.store.revision,
            self.store.document.elements.len(),
        ));
    }

    pub fn start_files_tour(&mut self) {
        self.close_tutorial_library();
        self.start_tour();
        let first = STEPS
            .iter()
            .position(|step| step.targets == FILE_BAR.targets)
            .expect("File bar starts the files tutorial");
        if let Some(tour) = self.guide.tour.as_mut() {
            tour.first = first;
            tour.step = first;
            tour.enter(
                first,
                self.store.revision,
                self.store.document.elements.len(),
            );
        }
    }

    pub fn skip_tour(&mut self) {
        if self.guide.tour.take().is_some_and(|tour| tour.first == 0) {
            self.guide.save();
        }
    }

    pub fn finish_tour(&mut self) {
        if self.guide.tour.take().is_some_and(|tour| tour.first != 0) {
            return;
        }
        self.guide.tour_completed = true;
        self.guide.save();
    }

    pub fn guide_back(&mut self) {
        if let Some(tour) = self.guide.tour.as_mut()
            && tour.step > tour.first
        {
            tour.step -= 1;
        }
    }

    /// Marks the current step tried when its real action has happened. Called after a commit
    /// and a region mark, so a stroke counts as soon as it lands.
    pub fn guide_tick(&mut self) {
        let Some(tour) = self.guide.tour.as_mut() else {
            return;
        };
        let step = tour.step;
        let Some(definition) = STEPS.get(step) else {
            return;
        };
        let (revision, elements) = tour.baseline(step);
        let done = match definition.requirement {
            Requirement::Pen => {
                self.tool == Tool::Pen
                    && self.store.revision > revision
                    && self.store.document.elements.len() > elements
            }
            Requirement::Mark => {
                self.store.revision > revision && self.store.document.elements.len() > elements
            }
            Requirement::None => true,
        };
        if done {
            tour.mark(step);
        }
    }

    /// Whether Next may leave the current step. It always may while a tour is open: trying the
    /// highlighted control is encouraged, never required, so nobody is trapped on a step.
    pub fn guide_can_advance(&self) -> bool {
        self.guide.tour.is_some()
    }

    pub fn guide_next(&mut self) {
        self.guide_tick();
        if !self.guide_can_advance() {
            return;
        }
        let Some(tour) = self.guide.tour.as_ref() else {
            return;
        };
        if tour.step + 1 >= STEPS.len() {
            self.finish_tour();
            return;
        }
        let next = tour.step + 1;
        let revision = self.store.revision;
        let elements = self.store.document.elements.len();
        if let Some(tour) = self.guide.tour.as_mut() {
            tour.step = next;
            tour.enter(next, revision, elements);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> StartupFacts {
        StartupFacts::default()
    }

    #[test]
    fn a_welcome_is_only_automatic_for_a_blank_first_start() {
        assert!(should_show_welcome(&facts()));
        for changed in [
            StartupFacts {
                scripted: true,
                ..facts()
            },
            StartupFacts {
                testing: true,
                ..facts()
            },
            StartupFacts {
                file_open: true,
                ..facts()
            },
            StartupFacts {
                has_elements: true,
                ..facts()
            },
            StartupFacts {
                recovery: true,
                ..facts()
            },
            StartupFacts {
                evidence: true,
                ..facts()
            },
            StartupFacts {
                welcome_seen: true,
                ..facts()
            },
            StartupFacts {
                foreign_state: true,
                ..facts()
            },
        ] {
            assert!(
                !should_show_welcome(&changed),
                "one quiet reason must win: {changed:?}"
            );
        }
    }

    #[test]
    fn every_scripted_headless_window_flag_is_quiet() {
        for flag in [
            "--snap",
            "--tree",
            "--video",
            "--script",
            "--window-script",
            "--replay",
            "--headless-document",
            "--trace",
            "--strip",
            "--html",
            "--frames",
            "--out",
            "--playground",
            "--export",
            "--canvas-only",
            "--serve",
        ] {
            let args = vec![flag.to_owned(), "value".to_owned()];
            assert!(
                scripted_invocation(&args),
                "{flag} must suppress the welcome"
            );
            let joined = vec![format!("{flag}=value")];
            assert!(
                scripted_invocation(&joined),
                "{flag}=value must suppress the welcome"
            );
        }
        assert!(!scripted_invocation(&[]));
        assert!(!scripted_invocation(&[
            "--file".into(),
            "drawing.json".into()
        ]));
        assert!(requests_document(&["--file".into(), "drawing.json".into()]));
        assert!(requests_document(&["--file=drawing.json".into()]));
        assert!(requests_document(&[
            "--headless-document".into(),
            "drawing.json".into()
        ]));
        assert!(!requests_document(&[]));
    }

    #[test]
    fn onboarding_state_round_trips_with_a_version() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-onboarding-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let path = dir.join("onboarding.json");
        let record = Record {
            version: VERSION,
            welcome_seen: true,
            tour_completed: true,
        };
        record.write(&path).unwrap();
        let (loaded, foreign) = Record::read(&path);
        assert_eq!(loaded, record);
        assert!(!foreign);
        let json = std::fs::read_to_string(&path).unwrap();
        assert!(json.contains("\"version\": 1"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_newer_state_file_is_read_but_never_rewritten() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-onboarding-newer-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("onboarding.json");
        let future = format!(
            "{{\"version\": {}, \"welcome_seen\": false, \"tour_completed\": true, \"extra\": 7}}",
            VERSION + 1
        );
        std::fs::write(&path, &future).unwrap();
        let (loaded, foreign) = Record::read(&path);
        assert!(foreign);
        assert!(loaded.tour_completed);
        let before = std::fs::read_to_string(&path).unwrap();
        let mut guide = Guide::start(false, false, false, false);
        guide.path = Some(path.clone());
        guide.foreign_state = true;
        guide.welcome_seen = true;
        guide.save();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn existing_user_evidence_does_not_depend_on_settings_alone() {
        let dir =
            std::env::temp_dir().join(format!("crtalo-evidence-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let none = EvidencePaths {
            config_dir: Some(dir.join("config")),
            settings: Some(dir.join("config/settings.json")),
            recents: Some(dir.join("data/recent.json")),
            hand: Some(dir.join("config/hand.json")),
            stamps: Some(dir.join("data/stamps")),
        };
        assert!(!has_existing_user_evidence(&none));

        // Recents alone are enough, even when settings were never written.
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/recent.json"), b"{}").unwrap();
        assert!(has_existing_user_evidence(&none));
        std::fs::remove_dir_all(dir).unwrap();

        let dir = std::env::temp_dir().join(format!(
            "crtalo-evidence-stamps-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(dir.join("stamps")).unwrap();
        std::fs::write(dir.join("stamps/a.rune-canvas.json"), b"{}").unwrap();
        let stamps = EvidencePaths {
            config_dir: Some(dir.join("missing-config")),
            settings: None,
            recents: None,
            hand: None,
            stamps: Some(dir.join("stamps")),
        };
        assert!(has_existing_user_evidence(&stamps));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_scripted_run_never_opens_or_writes_onboarding_state() {
        for (scripted, persist) in [(true, true), (true, false), (false, false)] {
            let guide = Guide::start(scripted, false, false, persist);
            assert!(
                guide.path.is_none(),
                "scripted={scripted} persist={persist} must be in-memory"
            );
            assert!(guide.tour.is_none());
        }
    }

    #[test]
    fn tour_records_the_entry_point_and_never_advances_a_required_step_alone() {
        let mut tour = Tour::new(4, 2);
        assert!(!tour.is_done(0));
        tour.step = 1;
        tour.enter(1, 7, 3);
        assert_eq!(tour.baseline(1), (7, 3));
        assert!(!tour.is_done(1));
        tour.mark(1);
        assert!(tour.is_done(1));
    }

    #[test]
    fn the_tour_has_short_steps_over_real_controls() {
        let targets: Vec<&str> = STEPS
            .iter()
            .flat_map(|step| step.targets.iter().copied())
            .collect();
        // Every control the user asked about is named somewhere on the tour, including the
        // Layers/Scenes panel, the Scene tool, Ask AI, Share, Settings and Help.
        for key in [
            "tool-pen",
            "tool-rect",
            "tool-arrow",
            "diagram-menu-trigger",
            "layers-toggle",
            "tool-scene",
            "open-ai",
            "share-toggle",
            "settings",
            "help",
            "chrome-brand",
            "image-open",
            "images-toggle",
            "image-pill-1",
            "image-row-1",
            "image-close-1",
            "file-menu-trigger",
        ] {
            assert!(targets.contains(&key), "{key} is part of the tour");
        }
        assert!(!targets.contains(&"tool-region"), "the region step is gone");
        assert!(
            !targets.contains(&"beautify"),
            "Beautify is gone from the tour"
        );
        assert!(
            STEPS.iter().all(|step| !step.body.contains("Beautify")
                && !step.body.contains("Ctrl+Enter")
                && !step.body.contains("Shift+C")),
            "the tour no longer names Beautify or its shortcuts"
        );
        for step in STEPS {
            assert!(!step.body.is_empty());
            assert!(
                step.body.len() <= 120,
                "body stays one short sentence: {}",
                step.body
            );
        }
        // Only the two hands-on steps ask for a real action; the rest are a look.
        let required = STEPS
            .iter()
            .filter(|step| step.requirement != Requirement::None)
            .count();
        assert_eq!(required, 2);
        assert_eq!(STEPS[0].requirement, Requirement::Pen);
        assert_eq!(STEPS[1].requirement, Requirement::Mark);
    }

    #[test]
    fn the_help_label_says_guided_tour_not_tutorial() {
        let mut guide = Guide::start(false, false, false, false);
        assert_eq!(guide.tutorial_label(), "Guided tour");
        guide.tour_completed = true;
        assert_eq!(guide.tutorial_label(), "Replay guided tour");
    }
}
