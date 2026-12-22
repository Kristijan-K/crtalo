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
/// responsive toolbar hid is skipped and another laid-out target (or fallback) is used instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub title: &'static str,
    pub body: &'static str,
    pub targets: &'static [&'static str],
    pub requirement: Requirement,
}

/// A named sequence of steps. The welcome tour, the separate files tour and the tutorial
/// walkthroughs all share the same step model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walkthrough {
    pub id: &'static str,
    pub steps: &'static [Step],
}

/// The six brief welcome steps.
pub const STEPS: &[Step] = &[
    Step {
        title: "Draw",
        body: "Click Pen (P) and sketch anywhere on the canvas.",
        targets: &["tool-pen"],
        requirement: Requirement::Pen,
    },
    Step {
        title: "Shapes",
        body: "Pick Rectangle (R) or Arrow (A) and drag one out to build diagrams.",
        targets: &["tool-rect", "tool-arrow"],
        requirement: Requirement::Mark,
    },
    Step {
        title: "Select & style",
        body: "Press V, click a mark, then change colour, fill or width in the style panel.",
        targets: &["tool-select", "style-panel"],
        requirement: Requirement::None,
    },
    Step {
        title: "Import",
        body: "Drop or paste a file, or use Insert ▾ or File → Import document….",
        targets: &["diagram-menu-trigger", "file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Save & export",
        body: "Ctrl+S saves; File also opens Save as, Export and Present.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Explore",
        body: "Open ? for shortcuts, tutorials and setup — or continue drawing locally.",
        targets: &["help", "settings"],
        requirement: Requirement::None,
    },
];

// The Files tutorial has its own tour, separate from the welcome path.
const FILE_BAR: Step = Step {
    title: "One bar for your drawings",
    body: "File shares the bar with numbered drawings. The name below belongs to the active canvas.",
    targets: &["chrome-brand"],
    requirement: Requirement::None,
};

pub const FILES_STEPS: &[Step] = &[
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

const FIRST_STEPS: &[Step] = &[
    Step {
        title: "Draw a mark",
        body: "Pick Pen (P) and drag on the canvas.",
        targets: &["tool-pen"],
        requirement: Requirement::Pen,
    },
    Step {
        title: "Add a shape",
        body: "Pick Rectangle (R) or Arrow (A) and drag one out.",
        targets: &["tool-rect", "tool-arrow"],
        requirement: Requirement::Mark,
    },
    Step {
        title: "Select & undo",
        body: "Press V to select a mark, and Ctrl+Z to undo any edit.",
        targets: &["tool-select", "undo"],
        requirement: Requirement::None,
    },
    Step {
        title: "Pan & zoom",
        body: "Space+drag pans; Ctrl+scroll or the controls at bottom left zoom.",
        targets: &["zoom-level", "fit"],
        requirement: Requirement::None,
    },
    Step {
        title: "Find shortcuts",
        body: "Press ? for every shortcut and the Tutorial library.",
        targets: &["help"],
        requirement: Requirement::None,
    },
];

const DIAGRAM_GUIDE: &[Step] = &[
    Step {
        title: "Open Insert",
        body: "Open Insert ▾ for swimlanes, ERD tables, charts, timelines and more.",
        targets: &["diagram-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Add boxes",
        body: "Pick Rectangle (R), Diamond (G) or Ellipse (O) and drag one out.",
        targets: &["tool-rect", "tool-diamond", "tool-ellipse"],
        requirement: Requirement::None,
    },
    Step {
        title: "Connect shapes",
        body: "Pick Arrow (A) or Line (L) and click two shapes to bind them.",
        targets: &["tool-arrow", "tool-line"],
        requirement: Requirement::None,
    },
    Step {
        title: "Tidy & align",
        body: "Select shapes (V) to tidy, align or make a scene from the selection bar.",
        targets: &["selection-bar", "tool-select"],
        requirement: Requirement::None,
    },
];

const SMART_IMPORT_GUIDE: &[Step] = &[
    Step {
        title: "Import a file",
        body: "Open File → Import document… for .pptx, .pdf or .xlsx, or drop or paste one.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Review & apply",
        body: "Pick slides, pages or sheets, check the review, then Import adds one undoable edit.",
        targets: &["undo", "file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Optional AI redraw",
        body: "AI redraw is optional per slide and uses the agent chosen in setup.",
        targets: &["settings", "open-ai"],
        requirement: Requirement::None,
    },
];

const SHARE_GUIDE: &[Step] = &[
    Step {
        title: "Copy a link",
        body: "Click Share at the top right; the join link is copied.",
        targets: &["share-toggle"],
        requirement: Requirement::None,
    },
    Step {
        title: "Join a drawing",
        body: "Guests paste the link under Open (Ctrl+O) → External and press Connect.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Control access",
        body: "In the Share popover choose Can edit or View only, or Stop sharing.",
        targets: &["share-toggle"],
        requirement: Requirement::None,
    },
];

const PRESENT_GUIDE: &[Step] = &[
    Step {
        title: "Start presenting",
        body: "Press F5 or open File → Present to show full-screen slides.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Choose slides",
        body: "Scenes, then frames, then the whole page supply the slides.",
        targets: &["tool-scene", "layers-toggle"],
        requirement: Requirement::None,
    },
    Step {
        title: "Presenter settings",
        body: "File → Presentation settings… sets controls, notes and timing.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
];

const EXPORT_GUIDE: &[Step] = &[
    Step {
        title: "Open Export",
        body: "Open File → Export… or press Ctrl+Shift+E.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Pick format & crop",
        body: "Choose PNG, SVG or PDF, then Drawing, Page or Selection.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Theme, size, destination",
        body: "Pick a theme and size; the new file never replaces another one.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
];

const TEMPLATES_GUIDE: &[Step] = &[
    Step {
        title: "Open Templates",
        body: "Open File → Templates… or Ctrl+Shift+P and Shift+Tab twice to Templates.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Open a board",
        body: "Choose New template… or Alt+E to edit a template on its board.",
        targets: &["template-board-bar", "file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Save template",
        body: "Arrange the board, then click Save template on the bottom bar.",
        targets: &[
            "template-board-save",
            "template-board-bar",
            "file-menu-trigger",
        ],
        requirement: Requirement::None,
    },
    Step {
        title: "Insert it",
        body: "Use Templates in the palette: Click or Enter pastes here, Ctrl+click or Ctrl+Enter opens a new drawing.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
];

const STYLE_GUIDE: &[Step] = &[
    Step {
        title: "Open Styles",
        body: "Open File → Styles… or Ctrl+Shift+P and Shift+Tab once to Styles.",
        targets: &["file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Open a style board",
        body: "Choose New style… or Alt+E to edit a style's board.",
        targets: &["style-board-bar", "file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Save & compile",
        body: "Write examples on the board, then click Save & compile (or Rules only for local rules).",
        targets: &["style-board-compile", "file-menu-trigger"],
        requirement: Requirement::None,
    },
    Step {
        title: "Use it in Ask AI",
        body: "In Ask AI, pick your style in the Style picker before running.",
        targets: &["open-ai"],
        requirement: Requirement::None,
    },
];

const STYLE_PANEL_GUIDE: &[Step] = &[
    Step {
        title: "Show the style panel",
        body: "Pick Pen (P), a shape tool, or select a mark to open its style panel.",
        targets: &["style-panel", "tool-pen"],
        requirement: Requirement::None,
    },
    Step {
        title: "Stroke & fill",
        body: "Change STROKE, FILL, WIDTH and OPACITY for new or selected items.",
        targets: &["stroke-hex-row", "style-panel", "tool-pen"],
        requirement: Requirement::None,
    },
    Step {
        title: "More options",
        body: "Open More for dash, arrow ends, corner radius and text colour.",
        targets: &["style-more", "style-panel", "tool-pen"],
        requirement: Requirement::None,
    },
];

/// Every walkthrough offered from a tutorial card's Guide me button.
pub const WALKTHROUGHS: &[Walkthrough] = &[
    Walkthrough {
        id: "files",
        steps: FILES_STEPS,
    },
    Walkthrough {
        id: "first-steps",
        steps: FIRST_STEPS,
    },
    Walkthrough {
        id: "diagram",
        steps: DIAGRAM_GUIDE,
    },
    Walkthrough {
        id: "smart-import",
        steps: SMART_IMPORT_GUIDE,
    },
    Walkthrough {
        id: "share",
        steps: SHARE_GUIDE,
    },
    Walkthrough {
        id: "present",
        steps: PRESENT_GUIDE,
    },
    Walkthrough {
        id: "export",
        steps: EXPORT_GUIDE,
    },
    Walkthrough {
        id: "templates",
        steps: TEMPLATES_GUIDE,
    },
    Walkthrough {
        id: "style",
        steps: STYLE_GUIDE,
    },
    Walkthrough {
        id: "style-panel",
        steps: STYLE_PANEL_GUIDE,
    },
];

/// Find a walkthrough by its canonical id.
pub fn walkthrough(id: &str) -> Option<&'static Walkthrough> {
    WALKTHROUGHS.iter().find(|w| w.id == id)
}

/// The Guide me walkthrough for a tutorial card id, if the card has one. New cards
/// (templates, styles) are matched by their stable ids and common aliases.
pub fn tutorial_walkthrough(tutorial_id: &str) -> Option<&'static Walkthrough> {
    let id = match tutorial_id {
        "first-five-minutes" | "first-steps" => "first-steps",
        "open-save-start" | "files" | "open-save-files" => "files",
        "smart-import" | "import-document" | "doc-import" | "import-presentation" => "smart-import",
        "live-share" | "share" | "share-live" | "collaborate" | "sharing" => "share",
        "present" | "presentation" | "present-full-screen" => "present",
        "export-drawing" | "export" | "export-replay" => "export",
        "style-panel" | "stroke-fill-opacity" => "style-panel",
        "make-a-style" | "styles" | "style" | "style-card" | "ai-style" | "style-board"
        | "use-a-style" => "style",
        "diagram" | "diagrams" | "make-a-diagram" | "swimlanes" | "erd-tables"
        | "insert-shapes" | "paste-diagrams" | "connectors-bind" => "diagram",
        "templates" | "template" | "template-boards" | "template-board" | "use-templates"
        | "make-a-template" | "reusable-templates" | "custom-templates" => "templates",
        id if id.contains("template") => "templates",
        id if id.contains("style") => "style",
        id if id.contains("diagram") => "diagram",
        id if id.contains("present") => "present",
        id if id.starts_with("export") => "export",
        id if id.contains("share") => "share",
        id if id.contains("smart") && id.contains("import") => "smart-import",
        _ => return None,
    };
    walkthrough(id)
}

/// The canonical walkthrough id for a tutorial card, for the view's Guide me button.
pub fn tutorial_walkthrough_id(tutorial_id: &str) -> Option<&'static str> {
    tutorial_walkthrough(tutorial_id).map(|w| w.id)
}

/// The tour's place: which walkthrough, which step, which ones were tried, and the revision each
/// started from.
#[derive(Clone, Debug, PartialEq)]
pub struct Tour {
    /// Always 0 today; kept so the view and older callers can count from the start of a walkthrough.
    pub first: usize,
    pub step: usize,
    /// The walkthrough's canonical id: "welcome", "files", or a tutorial walkthrough id.
    pub walkthrough: &'static str,
    steps: &'static [Step],
    done: Vec<bool>,
    entry_revision: Vec<u64>,
    entry_elements: Vec<usize>,
}

impl Tour {
    fn new(revision: u64, elements: usize) -> Self {
        Self::for_walkthrough("welcome", STEPS, revision, elements)
    }

    fn for_walkthrough(
        walkthrough: &'static str,
        steps: &'static [Step],
        revision: u64,
        elements: usize,
    ) -> Self {
        let mut tour = Self {
            first: 0,
            step: 0,
            walkthrough,
            steps,
            done: vec![false; steps.len()],
            entry_revision: vec![u64::MAX; steps.len()],
            entry_elements: vec![usize::MAX; steps.len()],
        };
        tour.enter(0, revision, elements);
        tour
    }

    fn enter(&mut self, step: usize, revision: u64, elements: usize) {
        if step < self.steps.len() && self.entry_revision[step] == u64::MAX {
            self.entry_revision[step] = revision;
            self.entry_elements[step] = elements;
            self.done[step] = self.steps[step].requirement == Requirement::None;
        }
    }

    pub fn is_done(&self, step: usize) -> bool {
        self.done.get(step).copied().unwrap_or(false)
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn is_welcome(&self) -> bool {
        self.walkthrough == "welcome"
    }

    pub fn current_step(&self) -> Option<&'static Step> {
        self.steps.get(self.step)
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

/// Entries in the config folder that belong to the installed service or to onboarding state
/// itself, not to someone who has already used Crtalo.
const NON_USER_CONFIG_ENTRIES: &[&str] = &[
    "service-token",
    "service-token.tmp",
    "onboarding.json",
    "onboarding.json.tmp",
];

/// Whether the config folder holds something a person created: settings, a hand profile, etc.
/// An empty folder or one holding only the service token is not evidence of a returning user.
fn config_has_user_entries(path: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        !name.starts_with('.') && !NON_USER_CONFIG_ENTRIES.contains(&name.as_ref())
    })
}

/// Whether anything on disk says this person has used Crtalo before.
pub fn has_existing_user_evidence(paths: &EvidencePaths) -> bool {
    let exists = |path: &Option<PathBuf>| path.as_deref().is_some_and(Path::exists);
    paths
        .config_dir
        .as_deref()
        .is_some_and(config_has_user_entries)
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
    /// Recovery was offered or answered in this run; the welcome never opens over or after it.
    pub(crate) recovery_seen: bool,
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
            recovery_seen: false,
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
            recovery_seen: false,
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
        self.tour.as_ref().and_then(|tour| tour.current_step())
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
        // A waiting recovery copy is a decision for the person. It, and any answer to it,
        // comes before the welcome and keeps the welcome from opening later in this run.
        if self.recovery.offer.is_some() {
            self.guide.recovery_seen = true;
        }
        let facts = StartupFacts {
            scripted: self.guide.scripted,
            testing: self.guide.testing,
            file_open: self.file.is_some(),
            has_elements: self.guide.existing_work || !self.store.document.elements.is_empty(),
            recovery: self.recovery.offer.is_some() || self.guide.recovery_seen,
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
        // Showing is not an answer: the record is written only when the person starts the
        // tour or skips it, so an interrupted first run is still welcomed next time.
        self.modal = Modal::Welcome;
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

    /// Starts or restarts the welcome tour. It never edits the drawing and never opens another
    /// dialog over the canvas.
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

    /// Starts a named walkthrough from the library, closing the library and any other dialog.
    /// Returns false when the id is not a known walkthrough.
    pub fn start_walkthrough(&mut self, id: &'static str) -> bool {
        let Some(walkthrough) = walkthrough(id).or_else(|| tutorial_walkthrough(id)) else {
            return false;
        };
        self.close_tutorial_library();
        self.modal = Modal::None;
        self.popover = None;
        self.context_menu = None;
        self.prompt.focused = false;
        self.guide.tour = Some(Tour::for_walkthrough(
            walkthrough.id,
            walkthrough.steps,
            self.store.revision,
            self.store.document.elements.len(),
        ));
        true
    }

    /// The separate Open & save files walkthrough.
    #[allow(dead_code)] // Kept as the direct entry point for tests and older callers.
    pub fn start_files_tour(&mut self) {
        let _ = self.start_walkthrough("files");
    }

    /// Starts the Guide me walkthrough for a tutorial card, if it has one.
    pub fn start_tutorial_tour(&mut self, tutorial_id: &str) -> bool {
        let Some(id) = tutorial_walkthrough_id(tutorial_id) else {
            return false;
        };
        self.start_walkthrough(id)
    }

    pub fn skip_tour(&mut self) {
        if let Some(tour) = self.guide.tour.take()
            && tour.is_welcome()
        {
            self.guide.save();
        }
    }

    pub fn finish_tour(&mut self) {
        let Some(tour) = self.guide.tour.take() else {
            return;
        };
        if !tour.is_welcome() {
            return;
        }
        self.guide.tour_completed = true;
        self.guide.save();
    }

    pub fn guide_back(&mut self) {
        if let Some(tour) = self.guide.tour.as_mut()
            && tour.step > 0
        {
            tour.step -= 1;
        }
    }

    /// Marks the current step tried when its real action has happened. Called after a commit
    /// and a region mark, so a stroke counts as soon as it lands.
    pub fn guide_tick(&mut self) {
        let Some(tour) = self.guide.tour.as_ref() else {
            return;
        };
        let step = tour.step;
        let Some(definition) = tour.current_step() else {
            return;
        };
        let requirement = definition.requirement;
        let (revision, elements) = tour.baseline(step);
        let done = match requirement {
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
        if done && let Some(tour) = self.guide.tour.as_mut() {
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
        if tour.is_empty() || tour.step + 1 >= tour.len() {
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
        std::fs::create_dir_all(dir.join("config")).unwrap();
        let none = EvidencePaths {
            config_dir: Some(dir.join("config")),
            settings: Some(dir.join("config/settings.json")),
            recents: Some(dir.join("data/recent.json")),
            hand: Some(dir.join("config/hand.json")),
            stamps: Some(dir.join("data/stamps")),
        };
        assert!(
            !has_existing_user_evidence(&none),
            "an empty config folder is not evidence of a returning user"
        );

        // A service token written by the installer or connect command is not user evidence.
        std::fs::write(dir.join("config/service-token"), b"token").unwrap();
        assert!(
            !has_existing_user_evidence(&none),
            "the config token alone is not evidence"
        );
        // Nor is the onboarding record itself.
        std::fs::write(dir.join("config/onboarding.json"), b"{}").unwrap();
        assert!(
            !has_existing_user_evidence(&none),
            "onboarding state alone is not evidence"
        );

        // Any real config file a person created is evidence, even when settings are missing.
        std::fs::write(dir.join("config/hand.json"), b"{}").unwrap();
        assert!(has_existing_user_evidence(&none));
        std::fs::remove_file(dir.join("config/hand.json")).unwrap();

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
    fn the_welcome_tour_has_six_brief_steps_over_real_controls() {
        assert_eq!(STEPS.len(), 6, "welcome tour is six brief steps");
        let titles: Vec<&str> = STEPS.iter().map(|step| step.title).collect();
        assert_eq!(
            titles,
            [
                "Draw",
                "Shapes",
                "Select & style",
                "Import",
                "Save & export",
                "Explore"
            ]
        );
        let targets: Vec<&str> = STEPS
            .iter()
            .flat_map(|step| step.targets.iter().copied())
            .collect();
        for key in [
            "tool-pen",
            "tool-rect",
            "tool-arrow",
            "tool-select",
            "style-panel",
            "diagram-menu-trigger",
            "file-menu-trigger",
            "help",
            "settings",
        ] {
            assert!(targets.contains(&key), "{key} is part of the welcome tour");
        }
        assert!(!targets.contains(&"tool-region"), "the region step is gone");
        assert!(!targets.contains(&"beautify"), "Beautify is gone");
        for step in STEPS {
            assert!(!step.body.is_empty());
            assert!(
                step.body.len() <= 120,
                "body stays one short sentence: {}",
                step.body
            );
        }
        let required = STEPS
            .iter()
            .filter(|step| step.requirement != Requirement::None)
            .count();
        assert_eq!(required, 2);
        assert_eq!(STEPS[0].requirement, Requirement::Pen);
        assert_eq!(STEPS[1].requirement, Requirement::Mark);
    }

    #[test]
    fn the_files_tour_stays_separate_from_the_welcome_tour() {
        let targets: Vec<&str> = FILES_STEPS
            .iter()
            .flat_map(|step| step.targets.iter().copied())
            .collect();
        for key in [
            "chrome-brand",
            "image-open",
            "images-toggle",
            "image-pill-1",
            "image-row-1",
            "image-close-1",
            "file-menu-trigger",
        ] {
            assert!(targets.contains(&key), "{key} is part of the files tour");
        }
        assert!(
            STEPS
                .iter()
                .all(|step| !step.targets.contains(&"image-open")),
            "the files tour no longer leaks into the welcome tour"
        );
        let files = walkthrough("files").expect("files walkthrough");
        assert_eq!(files.steps.len(), 6);
        assert_eq!(files.steps[0].targets, &["chrome-brand"]);
    }

    #[test]
    fn tutorial_cards_have_real_walkthroughs_including_new_template_and_style_ids() {
        for (card, id) in [
            ("first-five-minutes", "first-steps"),
            ("open-save-start", "files"),
            ("swimlanes", "diagram"),
            ("smart-import", "smart-import"),
            ("live-share", "share"),
            ("present", "present"),
            ("export-drawing", "export"),
            ("templates", "templates"),
            ("style", "style"),
            ("style-card", "style"),
            ("make-a-style", "style"),
            ("style-panel", "style-panel"),
        ] {
            let found = tutorial_walkthrough(card)
                .unwrap_or_else(|| panic!("{card} has a Guide me walkthrough"));
            assert_eq!(found.id, id, "{card} maps to {id}");
            assert!(!found.steps.is_empty());
        }
        assert!(tutorial_walkthrough("themes").is_none());
        for walkthrough in WALKTHROUGHS {
            assert!(!walkthrough.steps.is_empty());
            for step in walkthrough.steps {
                assert!(!step.title.is_empty());
                assert!(!step.body.is_empty());
                assert!(
                    step.body.len() <= 120,
                    "{} step body stays brief: {}",
                    walkthrough.id,
                    step.body
                );
                assert!(
                    !step.targets.is_empty(),
                    "{} step has a real highlight target",
                    walkthrough.id
                );
            }
        }
    }

    #[test]
    fn showing_the_welcome_writes_no_record_until_the_person_answers() {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-welcome-answer-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let path = dir.join("onboarding.json");
        let mut s = crate::app::tests::state();
        s.snapshot_only = false;
        s.guide.testing = false;
        s.guide.welcome_seen = false;
        s.guide.evidence = false;
        s.guide.existing_work = false;
        s.guide.path = Some(path.clone());
        s.auto_welcome();
        assert_eq!(s.modal, Modal::Welcome);
        assert!(!s.guide.welcome_seen);
        assert!(
            !path.exists(),
            "merely opening the welcome must not record it"
        );
        s.welcome_skip();
        assert!(s.guide.welcome_seen);
        let (record, foreign) = Record::read(&path);
        assert!(!foreign);
        assert!(record.welcome_seen, "answering records the welcome as seen");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_help_label_says_guided_tour_not_tutorial() {
        let mut guide = Guide::start(false, false, false, false);
        assert_eq!(guide.tutorial_label(), "Guided tour");
        guide.tour_completed = true;
        assert_eq!(guide.tutorial_label(), "Replay guided tour");
    }
}
