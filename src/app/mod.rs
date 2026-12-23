//! The editor's state. Behaviour lives in the sibling modules.
pub mod action_registry;
pub mod annotate;
mod assist;
pub mod automation;
pub mod boolean;
mod changes;
pub mod chart;
pub mod clipboard;
pub mod collab;
mod command;
pub mod command_palette;
pub mod components;
mod document;
pub mod jobs;
pub mod shapes_panel;
pub mod share_links;
pub(crate) use document::app_data;
#[cfg(test)]
mod compat_tests;
pub mod diagram;
pub mod doc_import;
pub mod drawing_search;
mod edit;
pub mod export;
pub mod files;
mod gesture;
pub mod guide;
pub mod hand;
pub mod headless;
pub mod help;
pub mod history;
mod image_thumbs;
mod images;
mod insert;
pub mod inspect;
mod keys;
pub mod layoutui;
mod lease;
pub mod links;
pub mod merge;
pub mod merge_queue;
pub(crate) mod office_clipboard;
pub mod palette;
pub mod paste;
pub(crate) mod paste_route;
mod present;
pub(crate) mod presentation_motion;
pub mod projects;
pub use present::{HudClock, click_highlight_button_label, present_fit, slide_list};
#[cfg(test)]
pub(crate) mod merge_tests;
pub(crate) mod recovery;
pub mod region;
mod replay_bar;
#[cfg(test)]
pub(crate) mod scene_cache_tests;
mod scene_edit;
mod selection;
mod setup;
pub mod smart_grid;
mod snapping;
pub mod style;
pub mod style_ui;
pub mod table;
pub mod template_ui;
pub mod templates;
#[cfg(test)]
pub(crate) mod tests;
pub mod text;
mod theme;
pub mod timeline;
pub(crate) mod tutorial_state;
pub mod uml;
pub mod updates;
pub mod voice_ui;
pub(crate) mod workspace_leases;

use crate::scene_frame::{self, SceneReplay};
pub use assist::{AiPanel, RunView};
pub use automation::{AutomationScope, AutomationState, AutomationTab};
pub use clipboard::PasteIntent;
pub use jobs::{Job, JobHolder, JobState};
pub use replay_bar::{ReplayBar, Speed};
pub use scene_edit::NarrationEdits;
// Command and Align2 are the chrome agent's entry point into this module; re-exported for a
// bin crate, where unused_imports cannot see a consumer outside this tree.
/// The boolean operation a `Command::Boolean` carries, re-exported for callers outside the
/// app module (the command palette and tool surfaces).
#[allow(unused_imports)]
pub use crate::boolean_ops::BooleanOp;
#[allow(unused_imports)]
pub use command::{Align2, Command, Defaults, Tool};
pub use document::{ExportFormat, close, close_request};
pub use export::{ExportPaceMode, ExportSizeMode, ExportState};
pub use insert::{InsertKind, InsertOptions};
pub use keys::on_key;
#[allow(unused_imports)]
pub use layoutui::{LayoutScope, LayoutSummary, LayoutUi};
#[allow(unused_imports)]
pub use selection::{HANDLES, Handle, HandleSet, Order, handles_for};

use crate::ai::{self, Client, Event, Settings};
use crate::assets::Assets;
use crate::persistence::Persistence;
use crate::render::RenderContext;
use crate::scene::{Document, Element, Flow, Store, Viewport};
use crate::themes::{Roots, ThemeChoice, Themes};
use document::startup_document;
use gesture::Gesture;
use headless::Headless;
use rune::{TextEdit, Tx};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// A small, app-owned dropdown or flyout, open at most one at a time: the file menu, the brush
/// flyout, a palette-set picker, or an arrowhead/font menu in the style panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popover {
    FileMenu,
    PresentationSettings,
    DiagramMenu,
    BrushFlyout,
    PaletteSets,
    MoreTools,
    /// The saved stamps, to place, rename or delete.
    Stamps,
    /// The Components library panel: masters, instances, tokens and styles.
    Components,
    /// The searchable shape-pack browser and pack manager.
    Shapes,
    /// Live Share link, access control, connected peers, and disconnect.
    Share,
    /// Edit → Paste as…: the readings the clipboard offered when the menu opened.
    PasteAs,
}

const SPINNER_FRAME: Duration = Duration::from_millis(350);
const UNSAVED_STATUS: &str = "Unsaved · Ctrl+S to save";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    None,
    Text,
    Picker,
    /// The starting dimensions of a structured insert.
    InsertOptions,
    Settings,
    /// Naming a stamp: a new one from the selection, or a new name for an existing one.
    StampName,
    /// Editing a stamp's palette: each entry's name and default colour.
    StampPalette,
    /// The structured editor for a selected timeline's lanes, tracks and events.
    Timeline,
    /// The chart editor: data, series, and axes and labels for a selected chart.
    Chart,
    /// In-place cell editor for an ordinary table.
    Table,
    /// Choosing which flowing connectors run while one scene is on screen. See scene_edit.rs.
    SceneFlows,
    /// The "My hand" calibration view: the canvas is replaced by six prompts.
    Calibrate,
    Help,
    /// The Updates dialog, from Help or Settings. See updates.rs.
    Updates,
    /// The first-run welcome. See guide.rs.
    Welcome,
    ConfirmDiscard,
    /// A local copy was saved while the live session continues: open it, or stay in the session.
    CopyChoice,
    /// Cancel on a reconnect's review would drop the guest's unconfirmed edits: confirm first.
    DiscardEdits,
    /// The Share chooser: a quick link or a persistent one.
    ShareChoice,
    /// The persistent link form: name, access, lifetime and guests.
    PersistentLink,
    /// File → Live connections: quick and persistent links, who is connected, and Stop all.
    LiveConnections,
    /// The replay bar is open; the canvas shows the replay and editing is off.
    Replay,
    /// The Export dialog is open; editing is off while its options are chosen.
    Export,
    /// The Open or Save As dialog is open. See files.rs.
    Files,
    /// Searchable, offline tutorials. The library never changes the drawing.
    Tutorials,
    /// The optional AI and chat setup guide. It changes settings only when asked to.
    Setup,
    /// The command palette (Ctrl+Shift+P): searchable actions, Find & replace, templates.
    CommandPalette,
    /// A drawing dropped on the canvas: Open it, or Merge it into this one.
    DropChoice,
    /// Smart Import: choose units of a document, review the result, then Import once. See doc_import.
    DocImport,
    /// Add or edit a clickable element link (web URL or local file).
    LinkEditor,
    /// Confirm before opening an external/executable local file or insecure http:// link.
    ConfirmOpenLink,
}

/// A drawing is moved once per open or new document, so boxing its document would only add an
/// indirection to every read of it.
#[allow(clippy::large_enum_variant)]
enum DocumentAction {
    New,
    Open {
        path: PathBuf,
        document: Document,
        bytes: Option<Vec<u8>>,
    },
    NewFromTemplate {
        document: Document,
        source_assets: Option<PathBuf>,
    },
}

/// Which end of a connector an inline edit is changing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectorLabelEnd {
    Start,
    End,
}

/// Buffers of the connector Start text and End text fields in the style panel. Boxed to keep
/// AppState small enough for deeply recursive test frames.
pub struct ConnectorLabelEdits {
    pub start: RefCell<TextEdit>,
    pub end: RefCell<TextEdit>,
}

impl Default for ConnectorLabelEdits {
    fn default() -> Self {
        Self {
            start: RefCell::new(TextEdit::new("")),
            end: RefCell::new(TextEdit::new("")),
        }
    }
}

/// One flowing connector prepared for the editor overlay. Rebuilt only when the committed
/// document's cache identity changes; particle positions are sampled every frame.
#[derive(Clone, Debug)]
pub(crate) struct FlowCacheItem {
    pub id: String,
    pub path: crate::flow::FlowPath,
    pub flow: Flow,
    pub stroke_width: f32,
    pub stroke: String,
    pub opacity: f32,
    /// World-space `[left, top, right, bottom]` padded for the largest particle.
    pub bounds: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FlowCache {
    pub revision: u64,
    pub items: Vec<FlowCacheItem>,
}

/// One element with an attached `Style.effect` prepared for the editor overlay or live layer.
#[derive(Clone, Debug)]
pub(crate) struct EffectCacheItem {
    pub id: String,
    pub geom: crate::effects::EffectGeometry,
    pub effect: crate::scene::Effect,
    pub stroke: String,
    pub stroke_width: f32,
    pub opacity: f32,
    /// World-space `[left, top, right, bottom]` padded for effect halos / motion.
    pub bounds: [f32; 4],
}

/// Reference to an incoming flowing connector targeting an element with `EffectTrigger::Arrival`.
#[derive(Clone, Debug)]
pub(crate) struct IncomingFlowRef {
    pub id: String,
    pub path_len: f32,
    pub flow: Flow,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct EffectCache {
    pub revision: u64,
    pub overlay_items: Vec<EffectCacheItem>,
    pub live_items: Vec<EffectCacheItem>,
    pub incoming_map: HashMap<String, Vec<IncomingFlowRef>>,
}

/// Boxed per-window flow state, keeping `AppState` small for deep test frames.
pub(crate) struct FlowState {
    pub cache: RefCell<FlowCache>,
    pub effect_cache: RefCell<EffectCache>,
    pub effect_selected: HashSet<String>,
    pub clock_start: Instant,
    pub last_activity: Instant,
    /// Editor flow seconds frozen while the setting is off; cleared when it comes back on.
    pub frozen_seconds: Cell<Option<f32>>,
    pub opacity: rune::Live<f32>,
    pub warned: bool,
    pub live_warned: bool,
    /// Whether the editor window currently has focus. Gates steady 30 Hz flow animation ticks.
    pub window_focused: bool,
    /// Cached smart-elbow segment handles for the current selection, keyed on `store.cache_key()`
    /// and selected element ids.
    pub segment_handles_cache:
        RefCell<Option<(u64, Vec<String>, Option<(String, Vec<smart_grid::SegmentHandle>)>)>>,
}

impl Default for FlowState {
    fn default() -> Self {
        Self {
            cache: RefCell::new(FlowCache::default()),
            effect_cache: RefCell::new(EffectCache::default()),
            effect_selected: HashSet::new(),
            clock_start: Instant::now(),
            last_activity: Instant::now(),
            frozen_seconds: Cell::new(None),
            opacity: rune::Live::new(1.0),
            warned: false,
            live_warned: false,
            window_focused: true,
            segment_handles_cache: RefCell::new(None),
        }
    }
}

/// How long with no input before the editor freezes connector flow.
const FLOW_IDLE: Duration = Duration::from_secs(60);
/// The most flowing connectors one editor frame draws.
pub(crate) const FLOW_FRAME_CAP: usize = 300;
/// The most Tier-A overlay element effects one editor frame draws.
pub(crate) const EFFECT_OVERLAY_CAP: usize = 300;
/// The most Tier-B live-excluded element effects one editor frame animates.
pub(crate) const EFFECT_LIVE_CAP: usize = 64;

/// A headless document replay: the source drawing, the prepared plan, the optional scene plan and
/// the frame time `poll` last drew. See `replay_frame` and `replay_flow_frame`.
struct HeadlessReplay {
    source: Document,
    tip: bool,
    plan: crate::replay::ReplayPlan,
    scenes: Option<SceneReplay>,
    seconds: Cell<f32>,
}

/// A shape/stencil armed from the Elements/Shapes drawer for repeated click-to-place until Esc.
#[derive(Clone, Debug, PartialEq)]
pub struct ArmedStencil {
    pub pack: String,
    pub id: String,
    pub name: String,
    pub size: [f32; 2],
}

pub struct AppState {
    pub store: Store,
    /// The live camera the interactive editor drives: the pan, zoom and drag offsets that move
    /// the cached tiles without a view rebuild. See `camera.rs`.
    pub camera: crate::camera::InteractiveCamera,
    /// The spatial tiles the interactive canvas mounts. See `render::tiles`.
    pub tiles: std::rc::Rc<crate::render::tiles::TileSource>,
    /// Coarse overview tiles shown during fast or zoomed-in pans until motion settles.
    pub overview_tiles: std::rc::Rc<crate::render::tiles::TileSource>,
    /// The tiled dot grid: one cached cell, reused for every dot.
    pub dot_grid: std::cell::RefCell<crate::render::tiles::DotGrid>,
    /// The window's device scale as the last view saw it, so tiles stay a constant size in
    /// device pixels on a HiDPI screen.
    pub display_scale: Cell<f32>,
    pub selected: Vec<String>,
    /// A part of the canvas the person marked with the Region tool, `[left, top, right, bottom]`
    /// in world units. Tidy and AI work only inside it. Never saved. See region.rs.
    pub region: Option<[f32; 4]>,
    pub tool: Tool,
    /// Style, brush and hand applied to a new element when nothing is selected.
    pub defaults: Box<Defaults>,
    pub modal: Modal,
    /// Temporary choices for the structured insert dialog; not part of the drawing.
    pub insert_options: Option<InsertOptions>,
    pub prompt: TextEdit,
    pub edit: TextEdit,
    pub edit_id: Option<String>,
    /// Set while the inline text editor is editing one of a connector's end labels.
    pub edit_connector_label: Option<ConnectorLabelEnd>,
    /// Buffers of the connector Start text and End text fields in the style panel.
    pub connector_label_edits: Box<ConnectorLabelEdits>,
    /// The structured timeline editor's form. Window state only: never saved or undone.
    pub timeline_edit: timeline::TimelineEditor,
    /// The chart editor's panels and grid cell. Window state only: never saved or undone.
    pub chart_edit: chart::ChartEditor,
    /// The in-place ordinary table cell editor. Window state only: never saved or undone.
    pub table_edit: table::TableEditor,
    /// Diagram block editing state: inner node, warnings list and live source preview.
    pub diagram: diagram::DiagramUi,
    /// UML class editing state: inline member row and Insert submenu.
    pub uml: uml::UmlUi,
    /// Clickable element link state: editor form, confirm dialog, hover & background launch outcomes.
    pub link_ui: Box<links::LinkUi>,
    /// The auto-layout panel, its captured scope and its canvas preview. Window state only: never saved or undone. See layoutui.rs.
    pub layoutui: layoutui::LayoutUi,
    draft_text: Option<Box<Element>>,
    /// The one small dropdown open at a time (file menu, brush flyout, ...).
    pub popover: Option<Popover>,
    /// Where the last secondary press landed, while the context menu it opened is shown.
    pub context_menu: Option<[f32; 2]>,
    /// Colours used recently, newest first, shared by the stroke and fill pickers.
    pub recent_colors: Vec<String>,
    /// Which built-in palette set the style panel's swatches show.
    pub palette_set: usize,
    /// The hex fields in the style panel: kept in sync with the selection's colour at every
    /// commit, via interior mutability so the read-only view can show them without clobbering
    /// text the user is still typing.
    pub stroke_hex: RefCell<TextEdit>,
    pub fill_hex: RefCell<TextEdit>,
    pub flow_hex: RefCell<TextEdit>,
    /// The colour of the selected SVG picture being changed: the one its swatch was pressed for.
    pub svg_colour: Option<String>,
    /// The hex field for that colour.
    pub svg_hex: RefCell<TextEdit>,
    /// The colours of the SVG last asked about, so the panel does not re-read the file each frame.
    pub svg_source: RefCell<Option<(String, Vec<String>)>>,
    /// The document before a style slider's drag began, so every frame of the drag can mutate
    /// the working document directly and the whole drag still commits as one undo step.
    style_drag: Option<Document>,
    /// A layer row's name is being renamed in place.
    pub renaming: Option<(String, TextEdit)>,
    /// Whether the layers/object list panel is open.
    pub layers_panel: bool,
    /// The quality inspector panel and its last report. Window state only, never saved. See inspect.rs.
    pub inspect: inspect::InspectState,
    /// Minimap visibility preference: `None` auto-shows when content extends past the viewport or
    /// the document has at least 20 elements; `Some(v)` records an explicit user toggle.
    pub minimap_visible: Option<bool>,
    /// Whether the pointer is currently dragging inside the minimap to pan the canvas.
    pub(crate) minimap_dragging: bool,
    /// Whether the minimap was mounted on the last committed `view()`, so live-only pan/zoom
    /// commits once if auto-visibility transitions across the viewport edge.
    pub(crate) minimap_shown_last_view: Cell<bool>,
    /// Whether the Scenes layer is shown: scenes are drawn, picked and listed. A window setting,
    /// never saved or undone. See scene_edit.rs.
    pub scenes_layer: bool,
    /// The scenes Suggest scenes proposes, shown as ghosts until they are applied or discarded.
    pub scene_suggestions: Option<Vec<[f32; 4]>>,
    /// The slide the Presentation settings preview is showing, by scene id. Window state only.
    pub presentation_preview: Option<String>,
    /// The speaker-notes text being typed for a scene, by scene id (see presentation_settings).
    pub scene_notes_edit: Option<(String, TextEdit)>,
    /// The scene whose "Flows in this scene…" dialog is open, while Modal::SceneFlows is active.
    pub scene_flows_for: Option<String>,
    /// Window-only narration edit buffers for Presentation settings (boxed: two text edits are
    /// large, and AppState is moved by value in hot paths).
    pub narration_edits: Box<NarrationEdits>,
    /// Settings > Voice draft, presentation voice picker and preview status.
    pub voice_ui: Box<voice_ui::VoiceUi>,
    /// Whether the style panel's "More" group is open.
    pub style_more: bool,
    paste_intent: PasteIntent,
    /// Monotonic sequence number incremented on each paste to invalidate stale async MIME reads.
    pub(crate) paste_seq: u64,
    /// The last elements copied in this window, so paste works without a system clipboard.
    copied: Vec<Element>,
    /// The alternatives offered for the last foreign paste.
    pub paste_choice: Option<paste::PasteChoice>,
    /// The rows of Edit → Paste as…, once the clipboard read answers. None while it is reading.
    pub(crate) paste_as_menu: Option<Vec<paste_route::PasteAsOption>>,
    /// The image tool: what a drag over the selected picture does, and a crop waiting for Enter.
    pub image_tool: annotate::ImageTool,
    /// Strength of new blur and pixelate regions (session only, default medium).
    pub obscure_strength: f32,
    /// Search and selection within the window-local tutorial library.
    pub tutorials: tutorial_state::TutorialState,
    /// The optional setup guide's page, report and pending reviews.
    pub setup: setup::SetupGuide,
    /// The install manifest, the update check and any update in progress. See updates.rs.
    pub updates: updates::UpdateState,
    pub settings_model: TextEdit,
    pub settings_server: TextEdit,
    /// The agent the setup guide has chosen for the AI panel, saved with the rest of the setup.
    pub settings_agent: crate::agents::Agent,
    /// The agents whose program is on PATH, found when the setup guide opened. Empty until then.
    pub setup_agents_found: Vec<crate::agents::Agent>,
    /// Whether the setup guide's model picker dropdown is expanded.
    pub model_picker_open: bool,
    /// The filter or custom model name typed into the setup guide's model picker.
    pub model_search: TextEdit,
    pub models: Vec<ai::Model>,
    pub default_model: Option<ai::Model>,
    pub model_message: String,
    pub settings: Settings,
    /// Persistent Live Share links: the Share chooser, the link form and Live connections.
    pub share_links: share_links::ShareLinks,
    /// Where stamps are kept; `None` uses `stamps::dir`.
    pub stamp_dir: Option<PathBuf>,
    /// The saved stamps, as last listed.
    pub stamps: Vec<crate::stamps::Stamp>,
    /// The name being typed for a stamp.
    pub stamp_name: TextEdit,
    /// The stamp being renamed; `None` saves the selection as a new one.
    pub stamp_target: Option<String>,
    /// The palette entry being changed in the inspector, and its hex field.
    pub stamp_colour: Option<String>,
    pub stamp_hex: RefCell<TextEdit>,
    /// The stamp whose palette is being edited, and each entry's name and colour fields.
    pub stamp_palette_target: Option<String>,
    pub stamp_palette_edit: Vec<(TextEdit, TextEdit)>,
    /// The Components library panel's window state. See components.rs.
    pub components_panel: components::ComponentsPanelState,
    /// Shapes panel window state. See shapes_panel.rs.
    pub shapes_panel: shapes_panel::ShapesPanelState,
    /// Loaded shape-pack registry, created on the first Shapes panel or palette use.
    pub shapes_registry: RefCell<Option<crate::packs::Registry>>,
    /// The person's own hand, taught in Settings; drawn for `Hand::Mine`.
    pub mine_hand: Option<crate::ink::HandProfile>,
    /// Where the taught hand is saved; `None` uses `hand::default_path`.
    pub hand_path: Option<PathBuf>,
    /// The calibration view's strokes, while Modal::Calibrate is open.
    pub calibration: hand::Calibration,
    pub ai_panel: AiPanel,
    /// The optional Automation panel: scripts and recipes against scoped previews. See automation.rs.
    pub automation: AutomationState,
    /// The window's switch for chats drawing here, when on.
    pub live: Option<crate::canvas_api::live::LiveBridge>,
    /// The replay being shown, while Modal::Replay is open.
    pub replay_bar: Option<ReplayBar>,
    /// The Export dialog's choices, kept between openings. See export.rs.
    pub export: ExportState,
    /// The Open or Save As dialog, while Modal::Files is open. See files.rs.
    pub files: Option<files::FilesDialog>,
    /// Recently opened and saved drawings and their folders.
    pub recents: files::Recents,
    /// Where the recent lists are kept; None keeps them in memory only (tests, snapshots).
    pub recents_path: Option<PathBuf>,
    /// The Crtalo project index: folders holding `.crtalo/drawings`. See projects.rs.
    pub projects: projects::ProjectIndex,
    /// Where the project index is kept (beside the recent list); None is in-memory only.
    pub projects_path: Option<PathBuf>,
    /// The Projects explorer panel's state. See projects.rs and view/projects_panel.rs.
    pub projects_panel: projects::ProjectsPanel,
    /// Whether this launch's background project scan has been started.
    pub(super) projects_scan_started: bool,
    /// The File menu's recent drawings and their thumbnails, made when the menu opens. See files.rs.
    pub menu_previews: Vec<files::Preview>,
    pub menu_thumbs: Option<crate::assets::Assets>,
    /// How far the menu's thumbnails had got when the window last drew it; see files_poll.
    pub menu_thumbs_seen: u64,
    /// The quick-start card's recent-drawing previews, prepared by the poll when the card is
    /// eligible (see files::ensure_quick_start_previews). Empty until then; the card falls
    /// back to a plain tile for a recent whose preview has not been prepared yet.
    pub quick_start_previews: Vec<files::Preview>,
    pub quick_start_thumbs: Option<crate::assets::Assets>,
    /// How far the quick-start thumbnails had got when the window last drew the card.
    pub quick_start_thumbs_seen: u64,
    /// The recents + theme the quick-start previews were built for; a change rebuilds them
    /// and cancels the previous background worker.
    pub(super) quick_start_preview_sig: Option<files::QuickStartPreviewSig>,
    pub(super) quick_start_thumb_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Last time the quick-start recents were statted for thumbnail freshness; the
    /// existence check runs at most once a second, not every poll tick.
    pub(super) quick_start_last_stat: Option<std::time::Instant>,
    /// The Settings category on show (0 = Appearance). Window state only.
    pub settings_section: usize,
    /// Whether Settings' theme chooser is expanded.
    pub settings_theme_open: bool,
    /// The theme chooser's search text.
    pub settings_theme_search: TextEdit,
    /// The presentation running, if any: its slide and camera. See present.rs.
    pub slideshow: Option<present::Presenting>,
    /// Ephemeral, per-slide replay plan and frame for a presentation intro. Never saved/undone.
    pub presentation_intro: Option<present::PresentationIntro>,
    /// Lazily built once per slide, retained for loops/revisits without per-frame plan work.
    presentation_intro_cache: HashMap<usize, present::PresentationIntroPlan>,
    /// The Presentation settings panel's inline motion preview, while one runs. Window state
    /// only: never saved, never undoable. See presentation_motion.rs.
    pub presentation_motion: Option<presentation_motion::PresentationMotion>,
    pub presentation_frame: Option<Document>,
    /// Retained outgoing slide document during a `Slide`/`Fade` transition with intros on.
    pub presentation_stage_from_doc: Option<Document>,
    /// GPU-driven live offsets and opacities for deck-stage slide transitions.
    pub stage_live: present::StageLive,
    /// Named versions of this drawing: the History panel and a preview. See history.rs.
    pub versions: history::VersionState,
    /// What the last AI run changed, until the next edit. See changes.rs.
    pub changes: changes::ChangeSet,
    /// Recovery copies of an untitled drawing, and the banner offering one. See recovery.rs.
    pub recovery: recovery::RecoveryState,
    /// The first-run welcome and the guided tour. Window state only, and never in the drawing.
    pub guide: guide::Guide,
    /// Help's tab and the What's new view. Window state only.
    pub help: help::HelpState,
    /// The command palette's mode, query, Find hits and status. Window state only.
    pub command_palette: command_palette::CommandPaletteState,
    /// The style board bar and its compile. See style_ui.rs.
    pub style_bar: style_ui::StyleBarState,
    /// The template board bar and its save. See template_ui.rs.
    pub template_bar: template_ui::TemplateBarState,
    /// Saved user templates, as last listed. See templates.rs.
    pub user_templates: Vec<templates::UserTemplate>,
    /// Where user templates are kept; None uses templates::user_dir.
    pub template_dir: Option<PathBuf>,
    /// Whether the blank-canvas quick starts were dismissed. Persisted beside the data.
    pub quick_start_dismissed: bool,
    pub cursor: Option<[f32; 2]>,
    pub canvas_size: [f32; 2],
    pub status: String,
    pub error: Option<String>,
    pub saving: bool,
    pub file: Option<PathBuf>,
    pub snapshot_only: bool,
    pub canvas_only: bool,
    pub headless: Headless,
    pub assets: Assets,
    /// The theme last drawn, for work that happens outside the view.
    pub dark: Cell<bool>,
    /// The system's dark setting as the window last saw it. Settings lists its colours with it.
    pub system_dark: Cell<bool>,
    /// The zoom the editor last drew at. A frame that changes it skips the overscan margin, so a
    /// zoom gesture does not build every element twice over. See `render::RenderContext::overscan`.
    pub last_zoom: Cell<f32>,
    /// Whether the window is in OS full screen as the last view saw it. A presentation enters and
    /// leaves full screen through `Tx::set_full_screen`, and restores it only if it changed it.
    pub full_screen: Cell<bool>,
    /// The colour themes, and the Omarchy theme they follow. See `theme.rs`.
    pub themes: Themes,
    /// When the window last checked Omarchy's theme.
    theme_checked: Option<Instant>,
    /// The panels drawn over the canvas, as `[left, top, right, bottom]` window points, from the
    /// last view. A file dropped over one is placed beside it.
    pub chrome: std::cell::RefCell<Vec<[f32; 4]>>,
    replay: Option<HeadlessReplay>,
    pub client: Option<Client>,
    /// The AI requests and chats working on this drawing, in the order they were made. See jobs.rs.
    pub jobs: Vec<jobs::Job>,
    /// Who holds which part of the drawing. See claims.rs.
    pub claims: crate::claims::Claims,
    pub preview: Option<Document>,
    /// Finished results waiting for a canvas gesture to end. See assist.rs.
    pending_commits: Vec<assist::PendingCommit>,
    /// The store revision the shown run preview was built from; None when it must be rebuilt.
    preview_revision: Option<u64>,
    /// How far each Markdown card is scrolled in the window, by element ID. Window state only:
    /// it is not saved, not undone and not in any export. See `scrolls_markdown`.
    pub md_scroll: HashMap<String, f32>,
    pub spinner: usize,
    waker: ai::SharedWake,
    gesture: Option<Gesture>,
    /// True while an active stylus stroke owns the current pen contact so Rune's emulated
    /// pointer Drag stream for the same contact is ignored until Drag(Up).
    suppress_pointer_drag: bool,
    /// Tracks whether `hold_shape_candidate()` was `Some` on the last poll/frame so crossing
    /// the `HOLD_MS` pause threshold triggers a redraw for the ghost preview.
    hold_preview_ready: bool,
    /// Space is held: a drag pans the view whatever the tool. See keys.rs.
    space_held: bool,
    /// A Space pan that outlived its drag: the toolkit can end a drag when a held key repeats, so
    /// the pan goes on from pointer moves while Space and a button stay down. See gesture.rs.
    space_pan: Option<crate::geometry::Point>,
    /// The view the drawing's file keeps. Viewing never changes it: a save writes this view back,
    /// not the one on screen. See `document.rs`.
    file_viewport: Viewport,
    /// Whether a drawing opened by this run is fitted to the window. See `fits_opened_drawings`.
    fits_opened_drawings: bool,
    /// A drawing was just opened and waits for the window's size before it is fitted.
    fit_pending: bool,
    /// A connector whose first click was made and whose second is awaited. See gesture.rs.
    pending_connector: Option<gesture::PendingConnector>,
    /// A shape/stencil armed from the Elements drawer for click-to-place (stays armed until Esc).
    pub armed_stencil: Option<ArmedStencil>,
    /// World-space neighbour-snap guide lines to draw while a selection is being dragged.
    pub snap_guides: Vec<[f32; 4]>,
    /// A fading laser trail: world point and when it was drawn. Never saved.
    pub laser_trail: Vec<([f32; 2], Instant)>,
    /// Flowing connectors, animation clock and overlay visibility for this window. See flow.rs.
    pub(crate) flow: Box<FlowState>,
    images: images::Images,
    pub images_open: bool,
    image_thumbs: image_thumbs::ImageThumbs,
    saved_revision: u64,
    persistence: Option<Persistence>,
    /// This window's writer lease on its file, with the path it is for. See lease.rs.
    lease: Option<(PathBuf, crate::file_lease::Lease)>,
    /// The lease the file is held by elsewhere, shown until Take over. See lease.rs.
    pub lease_notice: Option<crate::file_lease::Held>,
    /// When the lease was last refreshed, so the tick does not refresh it on every poll.
    lease_checked: Option<Instant>,
    /// The file the last look was for, so a retry while it is held elsewhere is throttled too.
    lease_path_checked: Option<PathBuf>,
    /// The workspace leases of this drawing, as the service keeps them (workspace_leases.rs).
    pub workspace_leases: workspace_leases::WorkspaceLeases,
    /// Zero-setup P2P Live Share session state (host or guest). See collab.rs.
    pub collab: collab::CollabState,
    /// A merge in progress: the analysis card, then the review. See merge.rs.
    pub merge: Option<merge::MergeReview>,
    /// Non-blocking banner shown after a merge completes (including clean / 0-conflict / no-change merges).
    pub merge_notice: Option<merge::MergeNotice>,
    /// The Smart Import window: selection, conversion, review and its one commit. See doc_import.
    pub doc_import: doc_import::DocImport,
    /// A drawing dropped on the canvas, waiting for Open or Merge.
    pub drop_path: Option<PathBuf>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}

/// Records the monitor the window is on (see `display.rs`). Snapshot, canvas-only and headless runs
/// never write the state folder, so they skip it.
fn observe_monitor(s: &AppState) {
    if s.snapshot_only || s.canvas_only || rune::is_headless() {
        return;
    }
    crate::display::observe(
        s.display_scale.get(),
        s.canvas_size,
        crate::paths::state_dir,
    );
}

/// Whether a drawing opened by this run is fitted to the window. Only an interactive window fits
/// it. Scripted, headless, replay and canvas-only runs keep the view that the file stores.
fn fits_opened_drawings(snapshot_only: bool, canvas_only: bool, headless_run: bool) -> bool {
    !snapshot_only && !canvas_only && !headless_run
}

fn arg_value(flag: &str) -> Option<String> {
    let args: Vec<_> = std::env::args().collect();
    args.windows(2).find(|a| a[0] == flag).map(|a| a[1].clone())
}

/// Static empty click map for replays where interactive clicks do not happen.
pub(super) fn empty_clicked_at() -> &'static HashMap<String, f32> {
    static EMPTY: std::sync::OnceLock<HashMap<String, f32>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(HashMap::new)
}

impl AppState {
    pub fn new() -> Self {
        let snapshot_only = std::env::args()
            .any(|a| a == "--snap" || a == "--tree" || a == "--video" || a == "--script");
        let canvas_only = std::env::args().any(|a| a == "--canvas-only");
        let path = arg_value("--headless-document")
            .or_else(|| arg_value("--file"))
            .map(PathBuf::from);
        let (document, opened, error) = startup_document(path);
        let headless = Headless::parse(&std::env::args().skip(1).collect::<Vec<_>>())
            .unwrap_or_else(|e| {
                eprintln!("Crtalo: {e}");
                std::process::exit(2);
            });
        let until = headless.until;
        let replay_settings = if std::env::args().any(|a| a == "--replay") || until.is_some() {
            // --replay-speed is a drawing multiplier; otherwise "natural" keeps the hand's own
            // unhurried pace and anything else is the wanted total length.
            let pace = match headless.replay_speed {
                Some(speed) => crate::replay::ReplayPace::Speed(speed),
                None => match arg_value("--replay-duration").as_deref() {
                    Some("natural") => crate::replay::ReplayPace::Speed(1.0),
                    Some(v) => crate::replay::ReplayPace::Duration(
                        v.parse::<f64>().unwrap_or(8.0).clamp(0.05, 24.0 * 3_600.0) as f32,
                    ),
                    None => crate::replay::ReplayPace::Duration(8.0),
                },
            };
            Some((
                document.clone(),
                pace,
                headless.replay_hold,
                std::env::args().any(|a| a == "--replay-tip"),
            ))
        } else {
            None
        };
        let waker = std::sync::Arc::new(std::sync::Mutex::new(None));
        let updates = updates::UpdateState::new(crate::paths::current(), waker.clone());
        let persistence = opened.as_ref().and_then(|(path, bytes)| {
            (!snapshot_only)
                .then(|| Persistence::start(path.clone(), Some(bytes.clone()), waker.clone()))
        });
        let file = opened.map(|(path, _)| path);
        // Snapshot, video and headless runs neither read nor change the person's recent list.
        // CRTALO_RECENT_FILE names another list, for demos and scripted checks.
        let recents_path = std::env::var_os("CRTALO_RECENT_FILE")
            .map(PathBuf::from)
            .or_else(|| (!snapshot_only && !canvas_only).then(|| app_data().join("recent.json")));
        // The project index lives beside the recent list, under the same conditions, unless
        // CRTALO_PROJECT_INDEX names another file (demos and scripted checks).
        let projects_path = std::env::var_os("CRTALO_PROJECT_INDEX")
            .map(PathBuf::from)
            .or_else(|| {
                recents_path
                    .as_deref()
                    .and_then(|p| p.parent())
                    .map(|d| d.join("projects.json"))
            });
        // First-run detection is decided here but the welcome is opened by setup(), after
        // recovery detection. Every scripted, headless, replay or test invocation is quiet, and
        // so is any run asked to open a document, even one that could not be loaded.
        let argv: Vec<String> = std::env::args().skip(1).collect();
        let has_work =
            guide::requests_document(&argv) || file.is_some() || !document.elements.is_empty();
        let scripted = guide::scripted_invocation(&argv) || rune::is_headless();
        let guide = guide::Guide::start(
            scripted,
            has_work,
            guide::has_existing_user_evidence(&guide::EvidencePaths::current(
                recents_path.as_deref(),
            )),
            !snapshot_only && !canvas_only,
        );
        let mine_hand = headless.hand.or_else(hand::saved);
        let canvas = headless
            .size
            .unwrap_or_else(crate::export::spec::default_canvas_size);
        let replay_narration = headless.narration.clone();
        let replay = replay_settings.map(|(document, pace, hold, tip)| {
            let prepared = crate::replay::ReplayPlan::only_themed_pace(
                &document,
                pace,
                mine_hand.as_ref(),
                headless.only.as_ref(),
                headless.dark,
            );
            // A scene replay needs scenes or frames; without them the replay is as it always was.
            let scenes = headless
                .replay_scenes
                .then(|| {
                    headless.scene_plan(
                        &document,
                        pace,
                        hold,
                        mine_hand.as_ref(),
                        canvas,
                        headless.dark,
                    )
                })
                .flatten();
            if let (Some(plan), crate::replay::ReplayPace::Duration(seconds)) = (&scenes, pace)
                && let Err(message) = plan.check_seconds(seconds)
            {
                eprintln!("Crtalo: {message}");
                std::process::exit(2);
            }
            let scenes = scenes.map(|mut plan| {
                if let Some(narration) = &replay_narration {
                    plan.set_narration_captions(narration.cues.clone(), narration.burned);
                }
                SceneReplay {
                    plan,
                    captions: headless.replay_captions,
                    dark: headless.dark,
                }
            });
            HeadlessReplay {
                source: document,
                tip,
                plan: prepared,
                scenes,
                seconds: Cell::new(0.0),
            }
        });
        let mut assets = match (&headless.assets, &file) {
            (Some(folder), _) => Assets::at(folder.clone()),
            (None, Some(path)) => Assets::for_document(path, document.embed_assets),
            (None, None) => Assets::untitled(),
        };
        if snapshot_only {
            assets = assets.blocking();
        }
        let status = match crate::scene::read_only_refusal(&document) {
            Some(message) => message,
            None if file.is_some() => "Opened".into(),
            None => UNSAVED_STATUS.into(),
        };
        let settings = Settings::load();
        let themes = Themes::load(
            Roots::from_env(),
            ThemeChoice::from_setting(&settings.theme),
        );
        // A headless snapshot does not talk to OpenCode, unless CRTALO_SNAPSHOT_AI is set: the
        // claims screenshot needs running AI jobs, and those need a client.
        let client_result = if snapshot_only && std::env::var_os("CRTALO_SNAPSHOT_AI").is_none() {
            None
        } else {
            Some(Client::start(settings.clone()))
        };
        let (client, ai_error) = match client_result {
            Some(Ok(client)) => (Some(client), None),
            Some(Err(e)) => (None, Some(e)),
            None => (None, None),
        };
        let (tx, rx) = mpsc::channel();
        let file_viewport = document.viewport.clone();
        let fits = fits_opened_drawings(
            snapshot_only,
            canvas_only,
            replay.is_some() || rune::is_headless(),
        );
        let fit_pending = fits && file.is_some();
        let mut doc_import = doc_import::DocImport::new(waker.clone());
        if doc_import::backend::formats_available() {
            let real = std::sync::Arc::new(doc_import::backend::RealBackend::new());
            real.refresh_ai(settings.clone(), client.clone());
            doc_import.backend = real;
        }
        let mut state = Self {
            share_links: share_links::ShareLinks::default(),
            store: Store::new(document).expect("loaded documents have already been validated"),
            camera: crate::camera::InteractiveCamera::new(),
            tiles: crate::render::tiles::TileSource::new(),
            overview_tiles: crate::render::tiles::TileSource::new(),
            dot_grid: std::cell::RefCell::new(crate::render::tiles::DotGrid::new()),
            display_scale: Cell::new(1.0),
            selected: Vec::new(),
            region: None,
            tool: Tool::Select,
            defaults: Box::default(),
            modal: Modal::None,
            insert_options: None,
            prompt: TextEdit::new(""),
            edit: TextEdit::new(""),
            edit_id: None,
            edit_connector_label: None,
            connector_label_edits: Box::default(),
            timeline_edit: timeline::TimelineEditor::default(),
            chart_edit: chart::ChartEditor::default(),
            table_edit: table::TableEditor::default(),
            diagram: diagram::DiagramUi::default(),
            uml: uml::UmlUi::default(),
            link_ui: Box::new(links::LinkUi::default()),
            layoutui: layoutui::LayoutUi::default(),
            draft_text: None,
            popover: None,
            context_menu: None,
            recent_colors: Vec::new(),
            palette_set: 0,
            stroke_hex: RefCell::new(TextEdit::new("")),
            fill_hex: RefCell::new(TextEdit::new("")),
            flow_hex: RefCell::new(TextEdit::new("")),
            style_drag: None,
            renaming: None,
            layers_panel: false,
            inspect: Default::default(),
            minimap_visible: None,
            minimap_dragging: false,
            minimap_shown_last_view: Cell::new(false),
            scenes_layer: false,
            scene_suggestions: None,
            presentation_preview: None,
            presentation_motion: None,
            scene_notes_edit: None,
            scene_flows_for: None,
            narration_edits: Box::new(NarrationEdits::new()),
            voice_ui: Box::new(voice_ui::VoiceUi::new()),
            style_more: false,
            paste_intent: PasteIntent::default(),
            paste_seq: 0,
            copied: Vec::new(),
            paste_choice: None,
            paste_as_menu: None,
            mine_hand,
            stamp_dir: None,
            stamps: Vec::new(),
            stamp_name: TextEdit::new(""),
            stamp_target: None,
            stamp_colour: None,
            stamp_hex: RefCell::new(TextEdit::new("")),
            stamp_palette_target: None,
            stamp_palette_edit: Vec::new(),
            components_panel: Default::default(),
            shapes_panel: Default::default(),
            shapes_registry: RefCell::new(None),
            hand_path: None,
            calibration: hand::Calibration::default(),
            image_tool: annotate::ImageTool::default(),
            obscure_strength: annotate::DEFAULT_OBSCURE_STRENGTH,
            svg_colour: None,
            svg_hex: RefCell::new(TextEdit::new("")),
            svg_source: RefCell::default(),
            tutorials: tutorial_state::TutorialState::default(),
            setup: setup::SetupGuide::default(),
            settings_model: TextEdit::new(settings.model.clone()),
            settings_server: TextEdit::new(settings.server.clone()),
            settings_agent: settings.agent,
            setup_agents_found: Vec::new(),
            model_picker_open: false,
            model_search: TextEdit::new(""),
            models: Vec::new(),
            default_model: None,
            model_message: String::new(),
            settings,
            ai_panel: AiPanel::default(),
            automation: AutomationState::default(),
            live: None,
            replay_bar: None,
            export: ExportState::default(),
            files: None,
            recents: recents_path
                .as_deref()
                .map(files::Recents::load)
                .unwrap_or_default(),
            recents_path,
            projects: projects_path
                .as_deref()
                .map(projects::ProjectIndex::load)
                .unwrap_or_default(),
            projects_panel: projects::ProjectsPanel::default(),
            projects_scan_started: false,
            projects_path,
            menu_previews: Vec::new(),
            menu_thumbs: None,
            menu_thumbs_seen: 0,
            quick_start_previews: Vec::new(),
            quick_start_thumbs: None,
            quick_start_thumbs_seen: 0,
            quick_start_preview_sig: None,
            quick_start_thumb_cancel: None,
            quick_start_last_stat: None,
            settings_section: 0,
            settings_theme_open: false,
            settings_theme_search: TextEdit::new(""),
            slideshow: None,
            presentation_intro: None,
            presentation_intro_cache: HashMap::new(),
            presentation_frame: None,
            presentation_stage_from_doc: None,
            stage_live: present::StageLive::new(),
            versions: Default::default(),
            changes: Default::default(),
            recovery: Default::default(),
            guide,
            help: help::HelpState::default(),
            command_palette: command_palette::CommandPaletteState::default(),
            style_bar: style_ui::StyleBarState::default(),
            template_bar: template_ui::TemplateBarState::default(),
            user_templates: Vec::new(),
            template_dir: None,
            quick_start_dismissed: command_palette::load_quick_start_dismissed(),
            cursor: None,
            canvas_size: [1200.0, 800.0],
            status,
            error: error.or(ai_error),
            saving: false,
            file,
            snapshot_only,
            canvas_only,
            headless,
            assets,
            dark: Cell::new(false),
            system_dark: Cell::new(false),
            last_zoom: Cell::new(1.0),
            full_screen: Cell::new(false),
            themes,
            theme_checked: None,
            chrome: std::cell::RefCell::new(Vec::new()),
            replay,
            client,
            jobs: Vec::new(),
            claims: crate::claims::Claims::default(),
            preview: None,
            pending_commits: Vec::new(),
            preview_revision: None,
            md_scroll: HashMap::new(),
            spinner: 0,
            waker,
            updates,
            gesture: None,
            suppress_pointer_drag: false,
            hold_preview_ready: false,
            space_held: false,
            space_pan: None,
            file_viewport,
            fits_opened_drawings: fits,
            fit_pending,
            pending_connector: None,
            armed_stencil: None,
            snap_guides: Vec::new(),
            laser_trail: Vec::new(),
            flow: Box::default(),
            images: Default::default(),
            images_open: false,
            image_thumbs: Default::default(),
            saved_revision: 0,
            lease: None,
            lease_notice: None,
            lease_checked: None,
            lease_path_checked: None,
            workspace_leases: workspace_leases::WorkspaceLeases::new(),
            collab: collab::CollabState::default(),
            merge: None,
            merge_notice: None,
            doc_import,
            drop_path: None,
            persistence,
            tx,
            rx,
        };
        annotate::start(&mut state);
        if !state.snapshot_only && !state.canvas_only && !cfg!(test) {
            state.defaults.apply_saved(&state.settings.arrow_defaults);
        }
        if let Some(path) = state.file.clone().filter(|_| !state.snapshot_only) {
            state.remember_recent(&path);
        }
        // The camera's cached tiles must agree with the view the document opened at.
        state.camera.snap_tile_zoom(&state.store.document.viewport);
        // A headless run (--snap, --script, ...) with a link joins too, and waits for the room to answer
        // before its events run, so the picture shows the guest or owner window, not the empty start.
        if !canvas_only {
            let join_link = arg_value("--join").or_else(|| {
                std::env::args()
                    .skip(1)
                    .find(|a| crate::collab::looks_like_share_link(a))
            });
            if let Some(link) = join_link {
                state.join_external_link(&link, None);
                if snapshot_only {
                    state.wait_for_snapshot_join();
                }
            }
        }
        // Snapshot aid (like --merge-show): File → Live connections, open at once.
        if arg_value("--live-show").is_some() {
            state.open_live_connections();
        }
        // --merge <file> with --file <ours> opens straight into the review (snapshots and CLI follow-ups).
        // Several --merge files make a queue, reviewed one after another ("1 of 3").
        let merge_paths: Vec<PathBuf> = std::env::args()
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|a| a[0] == "--merge")
            .map(|a| PathBuf::from(&a[1]))
            .collect();
        if !merge_paths.is_empty() {
            match state.start_merge_queue(merge_paths, merge::Stage::Reviewing) {
                Ok(()) => {
                    // next: applies the review and opens the following drawing of the queue.
                    if let Some(what) = arg_value("--merge-show") {
                        if what == "next" {
                            state.apply_merge(true);
                            state.review_merge();
                        } else {
                            state.merge_show(&what);
                        }
                    }
                }
                Err(e) => state.error = Some(e),
            }
        } else if !canvas_only {
            state.resume_pending_merge();
        }
        state
    }

    pub fn screen_to_world(&self, x: f32, y: f32) -> [f32; 2] {
        let v = &self.store.document.viewport;
        [(x - v.pan_x) / v.zoom, (y - v.pan_y) / v.zoom]
    }

    pub fn world_to_screen(&self, x: f32, y: f32) -> [f32; 2] {
        let v = &self.store.document.viewport;
        [x * v.zoom + v.pan_x, y * v.zoom + v.pan_y]
    }

    pub fn cursor_world(&self) -> [f32; 2] {
        let c = self
            .cursor
            .unwrap_or([self.canvas_size[0] * 0.5, self.canvas_size[1] * 0.5]);
        self.screen_to_world(c[0], c[1])
    }

    /// The size the replay's camera fits: the export's size when drawing headless, else the canvas.
    fn replay_canvas(&self) -> [f32; 2] {
        match (self.canvas_only, self.headless.size) {
            (true, Some(size)) => size,
            _ => self.canvas_size,
        }
    }

    /// Whether the view is the editor's. The editor builds a little past its window so that
    /// panning finds drawings ready. Exports, replays, presentations and canvas-only pictures draw
    /// exactly to the window.
    pub fn editor_view(&self) -> bool {
        !self.canvas_only
            && self.replay.is_none()
            && self.replay_bar.is_none()
            && self.slideshow.is_none()
    }

    /// Whether the canvas draws through the live camera and cached tiles: the interactive editor
    /// showing the drawing itself. Replays, presentations, previews and canvas-only pictures keep
    /// the full renderer, which draws exactly to the window.
    pub fn tiled_view(&self) -> bool {
        self.editor_view()
            && self.replay.is_none()
            && self.preview.is_none()
            && self.layoutui.preview_doc.is_none()
    }

    /// Whether a Move or Pan gesture (including a Space pan or minimap drag) is currently in flight.
    pub fn is_moving_or_panning(&self) -> bool {
        matches!(
            self.gesture,
            Some(Gesture::Move { .. } | Gesture::Pan { .. })
        ) || self.space_pan.is_some()
            || self.minimap_dragging
    }

    /// Whether a pointer pan gesture (Hand tool, Space pan, or minimap drag) is currently held.
    fn is_panning_gesture(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Pan { .. }))
            || self.space_pan.is_some()
            || self.minimap_dragging
    }

    /// Whether the minimap's auto-show heuristic wants it visible right now: non-empty document
    /// with at least 20 elements OR visible content extending beyond the current viewport.
    pub fn minimap_auto_should_show(&self) -> bool {
        let doc = self.drawn_document();
        if doc.elements.is_empty() {
            return false;
        }
        let scenes_on = self.scenes_layer;
        if doc.elements.len() >= 20 {
            return doc
                .elements
                .iter()
                .any(|e| !e.hidden && (scenes_on || e.kind != "scene"));
        }
        let Some(bounds) = crate::geometry::content_bounds(doc, |e| scenes_on || e.kind != "scene")
        else {
            return false;
        };
        let v = &self.store.document.viewport;
        let zoom = if v.zoom.is_finite() && v.zoom > 0.0 {
            v.zoom
        } else {
            1.0
        };
        let cw = self.canvas_size[0].max(420.0);
        let ch = self.canvas_size[1].max(350.0);
        let vx0 = -v.pan_x / zoom;
        let vy0 = -v.pan_y / zoom;
        let vx1 = (cw - v.pan_x) / zoom;
        let vy1 = (ch - v.pan_y) / zoom;
        bounds[0] < vx0 || bounds[1] < vy0 || bounds[2] > vx1 || bounds[3] > vy1
    }

    /// Effective minimap enabled state (explicit user toggle, or auto-show when `None`).
    pub fn minimap_effective_enabled(&self) -> bool {
        match self.minimap_visible {
            Some(v) => v,
            None => self.minimap_auto_should_show(),
        }
    }

    /// Whether the minimap should be rendered in a window of height `h`.
    pub fn minimap_is_shown(&self, h: f32) -> bool {
        // The Merge panel takes the bottom right corner while a review is open.
        if self.merge.is_some()
            || self.modal != Modal::None
            || self.presenting()
            || self.canvas_only
            || self.replay.is_some()
            || self.replay_bar.is_some()
        {
            return false;
        }
        // At minimum width the map would cover the drawer's close buttons.
        if self.images_open && self.canvas_size[0] < 500.0 {
            return false;
        }
        if h < 520.0 && (self.layers_panel || self.ai_panel.open) {
            return false;
        }
        self.minimap_effective_enabled()
    }

    /// Flip the minimap from its current effective visibility and remember the explicit choice.
    pub fn toggle_minimap(&mut self) {
        let on = self.minimap_effective_enabled();
        self.minimap_visible = Some(!on);
    }

    /// Explicitly hide the minimap (e.g. from its close `×` button).
    pub fn hide_minimap(&mut self) {
        self.minimap_visible = Some(false);
    }

    /// Whether any canvas pointer gesture is currently active.
    pub fn is_gesture_active(&self) -> bool {
        self.gesture.is_some()
    }

    /// Allocate a unique snapshot key (high bit set so it never collides with store cache keys)
    /// for an immutable drag-start Document snapshot. The counter is process-wide, not
    /// per-editor: two editors on one thread must never mint the same key for different
    /// snapshots, or the thread-local DocCache would hand one editor the other's geometry.
    pub(super) fn alloc_snapshot_key(&mut self) -> u64 {
        static NEXT_SNAPSHOT_KEY: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let key = NEXT_SNAPSHOT_KEY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        (1u64 << 63) | (key & !(1u64 << 63))
    }

    /// The key under which the tiles and the minimap may reuse the last DocCache build for
    /// what is drawn right now, skipping the O(total points) structural fingerprint of the
    /// whole document on every view commit. Some only while the drawn document is the
    /// committed store document itself and nothing may be mutating it in place:
    /// - a pointer gesture rewrites the working document as it drags (a Move drag is the
    ///   exception the canvas handles by keying its frozen drag-start snapshot instead);
    /// - a style slider drag mutates the selected elements in place until it commits on
    ///   release (style_drag holds the pre-drag document);
    /// - a replay writes successive frames into the store document.
    ///
    /// Previews and replay/presentation frames draw a different document than the store's, so
    /// the pointer check excludes them (and their in-place changes) too. Commits, undo and redo
    /// move the store revision, and opening another drawing mints a new store identity, so a
    /// Some here can never name different committed content. None falls back to fingerprinting.
    pub(crate) fn render_doc_key(&self) -> Option<u64> {
        if self.gesture.is_some() || self.style_drag.is_some() || self.replay.is_some() {
            return None;
        }
        if !std::ptr::eq(self.drawn_document(), &self.store.document) {
            return None;
        }
        Some(self.store.cache_key())
    }

    pub fn cancel_armed_stencil(&mut self) -> bool {
        self.armed_stencil.take().is_some()
    }

    pub fn has_placement_preview(&self) -> bool {
        self.armed_stencil.is_some()
            || self.tool.shape_kind().is_some()
            || matches!(self.gesture, Some(Gesture::ShapeDrop { .. }))
    }

    pub fn shape_drop_preview(&self) -> Option<(&str, &str, [f32; 2])> {
        match &self.gesture {
            Some(Gesture::ShapeDrop { pack, id, at }) => Some((pack.as_str(), id.as_str(), *at)),
            _ => None,
        }
    }

    pub fn placement_cursor(&self) -> Option<rune::Cursor> {
        if let Some(c) = self.pan_cursor() {
            return Some(c);
        }
        if self.armed_stencil.is_some() || self.tool.shape_kind().is_some() {
            return Some(rune::Cursor::Crosshair);
        }
        None
    }

    /// Whether the overlays and chrome are free of anything that places itself from the live
    /// viewport or the live document, so a deferred view rebuilds them exactly where they already
    /// are. Rune's debug `live_only` self-check re-runs the view and compares the tree.
    fn live_overlays_clear(&self) -> bool {
        self.tiled_view()
            && self.modal == Modal::None
            && self.paste_choice.is_none()
            && self.popover.is_none()
            && self.context_menu.is_none()
            && !self.connector_pending()
            && !self.has_placement_preview()
            && self.laser_trail.is_empty()
            // The floating bars and the chart tooltip place themselves with `world_to_screen`,
            // so a deferred view would leave them behind; they are hidden while moving or panning.
            && (self.is_moving_or_panning()
                || (self.selected_picture().is_none()
                    && self.selected_timeline().is_none()
                    && self.selected_chart().is_none()
                    && self.selected_diagram().is_none()
                    && !self.chart_tooltip_shown()
                    && !self.can_open_link()
                    && !self.link_ui.tooltip_shown.get()))
            && self.guide.tour.is_none()
            // The region's bar is placed beside the region with `world_to_screen`.
            && self.region.is_none()
            // A crop or redaction waiting for Enter reads the viewport too.
            && self.image_tool.draft.is_none()
            // An AI job's claim frame is drawn where its area lands on screen.
            && self.working_jobs() == 0
            && !self.collab.has_screen_overlays()
            // Peer cursors and selections ride the camera Lives, so they stay live
            // under pan, zoom and rigid moves; this only blocks the frame until a
            // committed view has bound their anchors.
            && self.collab.presence_live_ready()
            // A live frame is only possible once the tiles have a snapshot to shift.
            && self.tiles.visible_range().is_some()
    }

    /// Whether a pan can be drawn by moving the camera's live values alone. Anything the view
    /// draws from the viewport that is not inside the pan-translatable overlay container, or any
    /// gesture that rewrites the viewport as it mutates, must commit instead.
    pub fn can_live_only_pan(&self) -> bool {
        self.live_overlays_clear()
            && (self.gesture.is_none() || matches!(self.gesture, Some(Gesture::Pan { .. })))
            && self.minimap_shown_last_view.get()
                == self.minimap_is_shown(self.canvas_size[1].max(350.0))
    }

    /// Whether a rigid Move drag can be drawn by the camera's live values alone.
    ///
    /// The tiles keep the drag-start document with the moving ids excluded, the moving elements
    /// are drawn by the active layer under one live offset, snap guides ride their own live
    /// offsets, and the selection outlines and handles ride the same delta in window points. A
    /// bound connector or pin, or any overlay that reads the live document, needs a real commit
    /// instead.
    pub fn can_live_only_move(&self) -> bool {
        self.live_overlays_clear()
            && matches!(self.gesture, Some(Gesture::Move { .. }))
            && !self.active_move_has_dependents()
            // Scene badges and change outlines follow their elements as they move.
            && !self.scenes_layer
            && !self.changes.shown
    }

    /// Whether a zoom can be drawn by scaling the camera's cached tiles alone. Selection handles,
    /// scene badges, change outlines and the region frame have screen-space sizes read from the
    /// zoom, so every one of them must be hidden for the deferred view to match. Peer
    /// selection frames scale with the camera and peer cursors and typing badges
    /// counter-scale, so presence does not block the zoom.
    pub fn can_live_only_zoom(&self) -> bool {
        self.can_live_only_pan()
            && self.selected.is_empty()
            && !self.scenes_layer
            && !self.changes.shown
            && !self.link_ui.badges_shown.get()
            && self.region.is_none()
            && self.scene_suggestions.is_none()
            && self.merge.is_none()
    }

    /// The viewport to draw with: the window's, or what headless flags ask for.
    pub fn drawn_viewport(&self, size: [f32; 2]) -> Viewport {
        if let Some(viewport) = self.presented_viewport(size, Instant::now()) {
            return viewport;
        }
        if let Some(viewport) = self
            .replay_bar
            .as_ref()
            .and_then(|bar| bar.followed_viewport(size))
        {
            return viewport;
        }
        if !self.canvas_only {
            return self.store.document.viewport.clone();
        }
        // A scene replay puts its camera in the document it draws.
        if self
            .replay
            .as_ref()
            .is_some_and(|replay| replay.scenes.is_some())
        {
            return self.store.document.viewport.clone();
        }
        // A replay fits the finished drawing, not the part drawn so far.
        let document = self
            .replay
            .as_ref()
            .map_or(&self.store.document, |replay| &replay.source);
        self.headless.viewport(document, size)
    }

    /// What the canvas shows: the document, or a provisional AI change to it.
    pub fn drawn_document(&self) -> &Document {
        if let Some(bar) = &self.replay_bar {
            return &bar.frame;
        }
        if let Some(frame) = &self.presentation_frame {
            return frame;
        }
        if let Some((_, document)) = &self.versions.preview {
            return document;
        }
        if let Some(document) = &self.layoutui.preview_doc {
            return document;
        }
        self.preview.as_ref().unwrap_or(&self.store.document)
    }

    /// Whether the window scrolls Markdown cards: the live canvas showing the document itself. A
    /// picture, a presentation, a replay, a preview of an earlier version or of a suggested change
    /// shows every card from its top.
    pub fn scrolls_markdown(&self) -> bool {
        !self.canvas_only
            && !self.presenting()
            && std::ptr::eq(self.drawn_document(), &self.store.document)
    }

    /// The editor's flow time in seconds: wall time since the window opened, frozen while the
    /// "Animate connector flow" setting is off or after a minute without input.
    pub(crate) fn editor_flow_seconds(&self, now: Instant) -> f32 {
        if !self.settings.animate_flow {
            return self.flow.frozen_seconds.get().unwrap_or(0.0);
        }
        if let Some(frozen) = self.flow.frozen_seconds.get() {
            return frozen;
        }
        let since_input = now.saturating_duration_since(self.flow.last_activity);
        if since_input >= FLOW_IDLE {
            let idle_at = self.flow.last_activity + FLOW_IDLE;
            return idle_at
                .saturating_duration_since(self.flow.clock_start)
                .as_secs_f32();
        }
        now.saturating_duration_since(self.flow.clock_start)
            .as_secs_f32()
    }

    /// Records input that may resume frozen flow, waking the poll if it was idle.
    pub fn note_flow_activity(&mut self) {
        let now = Instant::now();
        let was_idle = now.saturating_duration_since(self.flow.last_activity) >= FLOW_IDLE;
        if was_idle {
            // Continue from the phase the idle freeze stopped at, not from wall time.
            let frozen = self.editor_flow_seconds(now);
            if frozen.is_finite() && frozen >= 0.0 {
                self.flow.clock_start = now
                    .checked_sub(Duration::from_secs_f32(frozen))
                    .unwrap_or(now);
            }
        }
        self.flow.last_activity = now;
        if was_idle {
            crate::ai::wake(&self.waker);
        }
    }

    /// Rebuilds the editor flow cache when the committed document identity or revision moves.
    pub(crate) fn ensure_flow_cache(&self) {
        let revision = self.store.cache_key();
        if self.flow.cache.borrow().revision == revision {
            return;
        }
        let document = &self.store.document;
        let index = crate::geometry::Index::new(document);
        let mut items = Vec::new();
        for e in &document.elements {
            if e.hidden || !crate::geometry::is_connector(e) {
                continue;
            }
            let Some(flow) = e.style.flow.clone() else {
                continue;
            };
            let path = crate::render::connector_flow_path(&index, e);
            if path.length <= 0.0 || !path.length.is_finite() {
                continue;
            }
            let mut bounds = [
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ];
            for point in &path.points {
                if !point.iter().all(|v| v.is_finite()) {
                    bounds = [
                        f32::INFINITY,
                        f32::INFINITY,
                        f32::NEG_INFINITY,
                        f32::NEG_INFINITY,
                    ];
                    break;
                }
                bounds[0] = bounds[0].min(point[0]);
                bounds[1] = bounds[1].min(point[1]);
                bounds[2] = bounds[2].max(point[0]);
                bounds[3] = bounds[3].max(point[1]);
            }
            if !bounds.iter().all(|v| v.is_finite())
                || bounds[2] < bounds[0]
                || bounds[3] < bounds[1]
            {
                continue;
            }
            let width = if e.style.stroke_width.is_finite() {
                e.style.stroke_width.max(0.0)
            } else {
                2.0
            };
            let pad = flow.size.max(0.0) * width * 0.5 + width + 2.0;
            bounds[0] -= pad;
            bounds[1] -= pad;
            bounds[2] += pad;
            bounds[3] += pad;
            items.push(FlowCacheItem {
                id: e.id.clone(),
                path,
                flow,
                stroke_width: width,
                stroke: e.style.stroke.clone(),
                opacity: e.style.opacity,
                bounds,
            });
        }
        *self.flow.cache.borrow_mut() = FlowCache { revision, items };
    }

    /// Rebuilds the cached element-effect lists when `store.cache_key()` changes.
    pub(crate) fn ensure_effect_cache(&self) {
        let revision = self.store.cache_key();
        if self.flow.effect_cache.borrow().revision == revision {
            return;
        }
        let document = &self.store.document;
        let index = crate::geometry::Index::new(document);
        let mut overlay_items = Vec::new();
        let mut live_items = Vec::new();
        let mut incoming_map: HashMap<String, Vec<IncomingFlowRef>> = HashMap::new();

        for e in &document.elements {
            if e.hidden || e.kind == "scene" {
                continue;
            }
            if crate::geometry::is_connector(e)
                && let Some(flow) = e.style.flow.as_ref()
            {
                let path = crate::render::connector_flow_path(&index, e);
                if path.length > 0.0 && path.length.is_finite() {
                    if let Some(bindings) = e.bindings.as_ref() {
                        if let Some(end_id) = bindings.end_id.as_deref()
                            && matches!(
                                flow.direction,
                                crate::scene::FlowDirection::Forward
                                    | crate::scene::FlowDirection::Both
                            )
                        {
                            incoming_map
                                .entry(end_id.to_owned())
                                .or_default()
                                .push(IncomingFlowRef {
                                    id: e.id.clone(),
                                    path_len: path.length,
                                    flow: flow.clone(),
                                });
                        }
                        if let Some(start_id) = bindings.start_id.as_deref()
                            && matches!(
                                flow.direction,
                                crate::scene::FlowDirection::Reverse
                                    | crate::scene::FlowDirection::Both
                            )
                        {
                            incoming_map
                                .entry(start_id.to_owned())
                                .or_default()
                                .push(IncomingFlowRef {
                                    id: e.id.clone(),
                                    path_len: path.length,
                                    flow: flow.clone(),
                                });
                        }
                    }
                }
            }
            let Some(effect) = e.style.effect.clone() else {
                continue;
            };
            let geom = crate::effects::EffectGeometry::for_element(&index, e);
            let width = if e.style.stroke_width.is_finite() {
                e.style.stroke_width.max(0.0)
            } else {
                2.0
            };
            let intensity = if effect.intensity.is_finite() {
                effect.intensity.clamp(0.1, 2.0)
            } else {
                1.0
            };
            let pad = (24.0 * intensity + width * 2.0 + 6.0).max(8.0);
            let bounds = [
                geom.bounds[0] - pad,
                geom.bounds[1] - pad,
                geom.bounds[2] + pad,
                geom.bounds[3] + pad,
            ];
            if !bounds.iter().all(|v| v.is_finite())
                || bounds[2] < bounds[0]
                || bounds[3] < bounds[1]
            {
                continue;
            }
            let item = EffectCacheItem {
                id: e.id.clone(),
                geom,
                effect,
                stroke: e.style.stroke.clone(),
                stroke_width: width,
                opacity: e.style.opacity,
                bounds,
            };
            if item.effect.kind.is_tier_b() {
                live_items.push(item);
            } else {
                overlay_items.push(item);
            }
        }
        *self.flow.effect_cache.borrow_mut() = EffectCache {
            revision,
            overlay_items,
            live_items,
            incoming_map,
        };
    }

    fn editor_visible_world_bounds(&self) -> [f32; 4] {
        let viewport = &self.store.document.viewport;
        let zoom = if viewport.zoom.is_finite() && viewport.zoom > 0.0 {
            viewport.zoom
        } else {
            1.0
        };
        let size = [self.canvas_size[0].max(1.0), self.canvas_size[1].max(1.0)];
        [
            -viewport.pan_x / zoom,
            -viewport.pan_y / zoom,
            (size[0] - viewport.pan_x) / zoom,
            (size[1] - viewport.pan_y) / zoom,
        ]
    }

    fn bounds_intersect(a: [f32; 4], b: [f32; 4]) -> bool {
        a[2] >= b[0] && a[0] <= b[2] && a[3] >= b[1] && a[1] <= b[3]
    }

    /// Whether any cached flowing connector's padded bounds meet the editor viewport.
    pub(crate) fn flow_in_view(&self) -> bool {
        self.ensure_flow_cache();
        let cache = self.flow.cache.borrow();
        if cache.items.is_empty() {
            return false;
        }
        let visible = self.editor_visible_world_bounds();
        cache
            .items
            .iter()
            .any(|item| Self::bounds_intersect(item.bounds, visible))
    }

    /// Whether any cached Tier-A overlay or Tier-B live element effect meets the editor viewport.
    pub(crate) fn effects_in_view(&self) -> (bool, bool) {
        self.ensure_effect_cache();
        let cache = self.flow.effect_cache.borrow();
        if cache.overlay_items.is_empty() && cache.live_items.is_empty() {
            return (false, false);
        }
        let visible = self.editor_visible_world_bounds();
        let overlay = cache
            .overlay_items
            .iter()
            .any(|item| Self::bounds_intersect(item.bounds, visible));
        let live = cache
            .live_items
            .iter()
            .any(|item| Self::bounds_intersect(item.bounds, visible));
        (overlay, live)
    }

    /// Visible Tier-B element IDs (capped at `EFFECT_LIVE_CAP`) that should be excluded from
    /// static tiles and drawn on the live overlay while editor animation is active.
    pub(crate) fn live_effect_excludes(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        if !self.tiled_view()
            || !self.settings.animate_flow
            || !self.flow.window_focused
            || self.presenting()
            || self.gesture.is_some()
            || self.is_moving_or_panning()
            || self.camera.is_zoom_settling()
            || self.camera.is_pan_draft()
        {
            return out;
        }
        let now = Instant::now();
        if now.saturating_duration_since(self.flow.last_activity) >= FLOW_IDLE {
            return out;
        }
        self.ensure_effect_cache();
        let cache = self.flow.effect_cache.borrow();
        if cache.live_items.is_empty() {
            return out;
        }
        let visible = self.editor_visible_world_bounds();
        for item in &cache.live_items {
            if out.len() >= EFFECT_LIVE_CAP {
                break;
            }
            if Self::bounds_intersect(item.bounds, visible) {
                out.insert(item.id.clone());
            }
        }
        out
    }

    /// The editor frame's animation state: hides the overlay while panning or zooming and
    /// schedules a 30 fps wake while any flowing connector or element effect is in view and the
    /// window is active. Returns `(active, state_changed)` so steady 30 Hz ticks do not starve
    /// idle tile prewarming.
    pub(crate) fn tick_editor_flow_detail(&mut self, now: Instant, tx: &mut Tx) -> (bool, bool) {
        self.flow.effect_selected.clear();
        self.flow
            .effect_selected
            .extend(self.selected.iter().cloned());
        self.ensure_flow_cache();
        self.ensure_effect_cache();
        let flow_empty = self.flow.cache.borrow().items.is_empty();
        let (effect_overlay_empty, effect_live_len) = {
            let fx = self.flow.effect_cache.borrow();
            (fx.overlay_items.is_empty(), fx.live_items.len())
        };
        if flow_empty && effect_overlay_empty && effect_live_len == 0 {
            if (self.flow.opacity.get() - 1.0).abs() > 0.001 {
                self.flow.opacity.set(1.0);
            }
            return (false, false);
        }
        let moving = self.is_moving_or_panning()
            || self.camera.is_zoom_settling()
            || self.camera.is_pan_draft();
        let opacity = if moving { 0.0 } else { 1.0 };
        let visibility_changed = (self.flow.opacity.get() - opacity).abs() > 0.001;
        if visibility_changed {
            self.flow.opacity.set(opacity);
        }
        let too_many = self.flow.cache.borrow().items.len() > FLOW_FRAME_CAP;
        let mut warned = false;
        if too_many && !self.flow.warned {
            self.flow.warned = true;
            self.status = format!("Too many animated connectors; showing {FLOW_FRAME_CAP}");
            warned = true;
        }
        if effect_live_len > EFFECT_LIVE_CAP && !self.flow.live_warned {
            self.flow.live_warned = true;
            self.status = format!("Too many live effects; animating {EFFECT_LIVE_CAP}");
            warned = true;
        }
        let idle = now.saturating_duration_since(self.flow.last_activity) >= FLOW_IDLE;
        let (overlay_in_view, live_in_view) = self.effects_in_view();
        let any_in_view = self.flow_in_view() || overlay_in_view || live_in_view;
        let active = self.tiled_view()
            && self.flow.window_focused
            && self.settings.animate_flow
            && !idle
            && !moving
            && self.gesture.is_none()
            && any_in_view;
        if active {
            tx.wake_after(Duration::from_millis(33));
        }
        (active, visibility_changed || warned)
    }

    pub(crate) fn tick_editor_flow(&mut self, now: Instant, tx: &mut Tx) -> bool {
        let (active, state_changed) = self.tick_editor_flow_detail(now, tx);
        active || state_changed
    }

    /// Sets the persisted "Animate connector flow" setting, saving immediately unless this is a
    /// snapshot or headless run. Turning it off freezes the editor and presentations at the
    /// current phase; turning it back on resumes from there.
    pub fn set_animate_flow(&mut self, on: bool) {
        if self.settings.animate_flow == on {
            return;
        }
        let status = if on {
            "Connector flow animation on"
        } else {
            "Connector flow animation off"
        };
        let now = Instant::now();
        let phase = if on {
            self.flow
                .frozen_seconds
                .get()
                .filter(|seconds| seconds.is_finite())
                .map(|seconds| seconds.max(0.0))
                .unwrap_or(0.0)
        } else {
            let frozen = self.editor_flow_seconds(now);
            if frozen.is_finite() {
                frozen.max(0.0)
            } else {
                0.0
            }
        };
        if self.snapshot_only || self.canvas_only {
            self.settings.animate_flow = on;
        } else {
            match ai::Settings::update(|s| s.animate_flow = on) {
                Ok(next) => self.settings = next,
                Err(error) => {
                    self.error = Some(format!("Settings: {error}"));
                    return;
                }
            }
        }
        if on {
            self.flow.clock_start = now
                .checked_sub(Duration::from_secs_f32(phase))
                .unwrap_or(now);
            self.flow.frozen_seconds.set(None);
            self.flow.last_activity = now;
        } else {
            self.flow.frozen_seconds.set(Some(phase));
        }
        self.status = status.into();
    }

    pub fn toggle_animate_flow(&mut self) {
        let on = !self.settings.animate_flow;
        self.set_animate_flow(on);
    }

    pub fn render_context<'a>(
        &'a self,
        viewport: &'a Viewport,
        size: [f32; 2],
        dark: bool,
    ) -> RenderContext<'a> {
        let mut context = RenderContext::new(viewport, size, dark, &self.assets);
        context.mine = self.mine_hand.as_ref();
        if self.scrolls_markdown() {
            context.scroll = Some(&self.md_scroll);
        }
        if self.canvas_only {
            context.paper = self.headless.paper.as_deref();
            context.only = self.headless.only.as_ref();
        }
        let now = Instant::now();
        if let Some(frame) = self.replay_flow_frame() {
            context.flow = Some(frame);
        } else if let Some(frame) = self.presentation_flow_frame(now) {
            context.flow = Some(frame);
        } else if let Some(bar) = &self.replay_bar {
            context.flow = Some(bar.flow_frame());
        } else if self.tiled_view() && self.headless.replay_flow {
            context.flow = Some(crate::render::FlowFrame {
                seconds: self.editor_flow_seconds(now),
                clock: crate::flow::FlowClock::Always,
                effect_clock: Some(crate::effects::EffectClock::Editor {
                    selected: &self.flow.effect_selected,
                }),
                highlights: &[],
                triggered_flows: None,
            });
        }
        context
    }

    /// The connector-flow and element-effect clock for a headless document replay, or `None`
    /// outside one or when `--replay-flow off` (or `--replay-effects off`) turned them off.
    /// The frame time was recorded by `poll`.
    fn replay_flow_frame(&self) -> Option<crate::render::FlowFrame<'_>> {
        let replay = self.replay.as_ref()?;
        if !self.headless.replay_flow {
            return None;
        }
        let (clock, effect_clock) = match &replay.scenes {
            Some(scene) => (
                crate::flow::FlowClock::Scenes {
                    starts: scene.plan.flow_starts(),
                },
                crate::effects::EffectClock::Scenes {
                    starts: scene.plan.flow_starts(),
                    clicked_at: empty_clicked_at(),
                },
            ),
            None => (
                crate::flow::FlowClock::Replay {
                    drawn_at: replay.plan.drawn_at(),
                },
                crate::effects::EffectClock::Replay {
                    drawn_at: replay.plan.drawn_at(),
                },
            ),
        };
        Some(crate::render::FlowFrame {
            seconds: replay.seconds.get(),
            clock,
            highlights: &[],
            effect_clock: Some(effect_clock),
            triggered_flows: None,
        })
    }

    /// Commit `document` as one step. Returns whether it is now the current document.
    pub fn commit(&mut self, mut document: Document) -> bool {
        // Edit on the canvas (merge.rs) holds the working copy; only what its box may hold can change.
        if self.merge.as_ref().is_some_and(|r| r.edit.is_some()) {
            return self.merge_edit_commit(document);
        }
        // A merge under review changes nothing until Apply, which takes the review out first.
        if self.merge.is_some() {
            self.status = "Review the merge first: Apply merge or Cancel".into();
            return false;
        }
        // A drawing a newer build wrote is read-only: viewing and exporting still work.
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            self.status = message;
            return false;
        }
        if let Some(message) = self.collab.read_only_refusal() {
            self.status = message;
            return false;
        }
        if let Some(message) = self.share_links_refusal() {
            self.status = message;
            return false;
        }
        // A version being previewed is read-only until the preview is closed.
        if self.versions.preview.is_some() {
            self.status = "Close the version preview to edit".into();
            return false;
        }
        // Scenes that are added or removed keep their numbers in order. See scene_edit.rs.
        scene_edit::settle(&self.store.document, &mut document);
        // Smart-grid connectors follow edits in the same undo step, without touching elements
        // a claim, lease or merge review owns. A no-op edit changes nothing, and drawings with
        // smart grid off pay only the cheap enabled scan.
        if crate::canvas_api::auto_recompute::enabled(&document) && document != self.store.document
        {
            crate::canvas_api::auto_recompute::recompute_for_claims(&mut document, &self.claims);
        }
        // A person's edit may not change what an AI job owns or is working on. See jobs.rs.
        if let Some(message) = self.claim_refusal(&self.store.document, &document) {
            self.error = Some(message);
            return false;
        }
        // Any other commit is a new document than the layout preview was planned
        // from, so the preview goes. Applying a layout discards it first itself.
        self.discard_layout_preview();
        // Any edit ends the chooser; choosing again re-opens it after its own commit.
        self.paste_choice = None;
        self.merge_notice = None;
        // A crop waiting for Enter refers to the picture as it was.
        self.image_tool.draft = None;
        let before = self.store.document.clone();
        let committed = match self.store.commit(document) {
            Ok(true) => {
                self.preview = None;
                self.changes = changes::ChangeSet::default();
                self.collab_after_commit(&before, &self.store.document.clone(), true);
                self.queue_save();
                true
            }
            Ok(false) => true,
            Err(e) => {
                self.error = Some(e);
                false
            }
        };
        // A stroke or shape that just landed can complete the current tour step.
        self.guide_tick();
        committed
    }

    /// Close the global error banner. New errors replace it, and it stays until dismissed.
    pub fn dismiss_error(&mut self) {
        self.error = None;
    }

    /// Dismiss the post-merge summary banner.
    pub fn dismiss_merge_notice(&mut self) {
        self.merge_notice = None;
    }

    /// Undo the merge announced by the summary banner and dismiss the banner.
    pub fn undo_merge_notice(&mut self) {
        self.merge_notice = None;
        self.undo(false);
    }
}

/// How far before a segment's first frame the clock may read and still be before it. A frame is
/// 1/30 s or more, so this only absorbs the rounding of `seconds` from the clock.
const SEGMENT_SLACK: f32 = 1e-4;

/// The replay's canvas at `seconds`. Before `from` (a video segment's first frame) it is blank:
/// those frames are not written, so drawing them would only cost time.
pub fn replay_frame(
    plan: &crate::replay::ReplayPlan,
    scenes: Option<&SceneReplay>,
    document: &Document,
    seconds: f32,
    tip: bool,
    from: Option<f32>,
    canvas: [f32; 2],
) -> Document {
    if from.is_some_and(|from| seconds + SEGMENT_SLACK < from) {
        return Document {
            version: document.version,
            meta: document.meta.clone(),
            viewport: document.viewport.clone(),
            elements: Vec::new(),
            embed_assets: false,
            embedded_assets: Default::default(),
            requires: document.requires.clone(),
            components: Vec::new(),
            tokens: Vec::new(),
            named_styles: Vec::new(),
        };
    }
    match scenes {
        Some(scenes) => scene_frame::frame(
            &scenes.plan,
            document,
            seconds,
            canvas,
            tip,
            scenes.captions.then_some(scenes.dark),
        ),
        None => plan.moment(document, seconds, tip),
    }
}

pub fn poll(s: &mut AppState, clock: f64, tx: &mut Tx) -> bool {
    let expired = s.prune_paste_choice();
    if let Some(replay) = &s.replay {
        let seconds = s.headless.until.unwrap_or(clock as f32);
        replay.seconds.set(seconds);
        let canvas = s.replay_canvas();
        s.store.document = replay_frame(
            &replay.plan,
            replay.scenes.as_ref(),
            &replay.source,
            seconds,
            replay.tip,
            s.headless.replay_from,
            canvas,
        );
        return true;
    }
    let now = Instant::now();
    let stylus_changed = s.drain_stylus_events(tx);
    let presenting = s.presentation_busy(now);
    observe_monitor(s);
    s.tick_recovery(now);
    s.tick_parked_images(now, tx);
    if let Some(wait) = s.tick_lease(now) {
        tx.wake_after(wait);
    }
    if let Some(wait) = s.tick_workspace_leases(now) {
        tx.wake_after(wait);
    }
    let theme_changed = s.theme_tick(now, tx);
    let updates = s.poll_updates(now, tx);
    let collab = s.collab_poll(tx);
    let shares = s.share_links_poll(tx);
    let imported = s.poll_doc_import();
    let link_done = s.poll_link_outcomes();
    let previews = s.files_poll() | s.projects_poll() | s.tick_image_thumbs();
    // A presentation's auto-advance clock: wakes at its deadline rather than polling. See present.rs.
    let clock = s.tick_presentation(now);
    if let Some(wait) = clock.wake {
        tx.wake_after(wait);
    }
    if let Some(wait) = s.share_links_wake() {
        tx.wake_after(wait);
    }
    let changed = s.poll(tx)
        || expired
        || presenting
        || theme_changed
        || previews
        || clock.changed
        || shares
        || imported
        || link_done;
    // A laser trail fades over its lifetime, so it needs frames while any point remains; the
    // trail also clears itself here once the last point is older than LASER_LIFETIME.
    s.prune_laser();
    let laser = !s.laser_trail.is_empty();
    if laser {
        tx.wake_after(Duration::from_millis(30));
    }
    // A motion preview in the Presentation settings panel animates its preview box at frame
    // pace while it runs, and asks for no frames once it lands. See presentation_motion.rs.
    let motion_tick = s.tick_presentation_motion(now);
    if let Some(wait) = motion_tick.wake {
        tx.wake_after(wait);
    }
    let diagram_tick = s.tick_diagram_preview(now, tx);
    let uml_tick = s.tick_uml_preview(now, tx);
    // A zoom that has rested for the settle period owes a crisp rebuild: mark the frame changed
    // so the view reruns and the tiles rasterize at the new zoom. See
    // `InteractiveCamera::zoom_settle_remaining`: wake at the remaining delay in force (the
    // pressured one included), so the settle lands even when no gesture handler armed the wake.
    let settle_now = Instant::now();
    let settled = s.tiled_view()
        && s.camera
            .settle_if_due(&s.store.document.viewport, settle_now);
    if settled {
        s.overview_tiles.clear();
    } else if s.tiled_view()
        && let Some(remaining) = s.camera.zoom_settle_remaining(settle_now)
        && remaining > Duration::ZERO
    {
        tx.wake_after(remaining);
    }
    let pan_settled =
        s.tiled_view() && !s.is_panning_gesture() && s.camera.settle_pan_if_due(settle_now);
    if pan_settled {
        s.tiles.set_panning(false);
        s.overview_tiles.set_panning(false);
        s.overview_tiles.clear();
    }
    let (flow_active, flow_state_changed) = s.tick_editor_flow_detail(Instant::now(), tx);
    let hold_now = s.hold_shape_candidate().is_some();
    let hold_changed = hold_now != s.hold_preview_ready;
    s.hold_preview_ready = hold_now;
    let non_flow_changed = changed
        || stylus_changed
        || hold_changed
        || updates
        || collab
        || settled
        || pan_settled
        || laser
        || flow_state_changed
        || motion_tick.changed
        || diagram_tick
        || uml_tick;
    let any_changed = non_flow_changed || flow_active;
    if s.tiled_view()
        && !non_flow_changed
        && s.gesture.is_none()
        && !s.minimap_dragging
        && !s.camera.is_zoom_settling()
        && !s.camera.is_pan_draft()
        && s.tiles.prewarm_ink(Duration::from_millis(3))
    {
        tx.wake_after(Duration::from_millis(16));
    }
    any_changed
}
pub fn setup(s: &mut AppState, waker: rune::Waker) {
    s.assets.set_waker(waker.clone());
    // Recovery comes first: a waiting copy is a decision for the person, never something a
    // first-run card covers.
    s.find_recovery_offer();
    s.auto_welcome();
    if let Ok(mut slot) = s.waker.lock() {
        *slot = Some(waker.clone());
    }
    crate::tablet::set_waker(s.waker.clone());
    // The first Omarchy check comes from a poll; this one wakes the window for it, as poll re-arms itself.
    if s.themed() && s.themes.watches_omarchy() {
        let shared = s.waker.clone();
        std::thread::spawn(move || {
            std::thread::sleep(theme::CHECK_EVERY);
            ai::wake(&shared);
        });
    }
}
