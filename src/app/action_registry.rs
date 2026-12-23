//! The action registry: every action the command palette can offer, in one place.
//!
//! The palette itself knows how to search, navigate and draw a list; it does not know what a
//! "Copy style" or a "Fit selection" is. That knowledge lives here, as data plus one dispatch
//! function, so a feature added later registers in three small steps:
//!
//! 1. Add rows to the static table in 'builtin_actions' below (or entries to
//!    'extension_actions', the reserved hook for other waves), with a stable id, a title, a
//!    category, search keywords and the shortcut people already know, if any.
//! 2. Give the action a kind: an existing 'Command', a 'Tool', an insert, a template, a recent
//!    drawing, or a 'UiAction' when it needs the window transaction.
//! 3. If a new 'UiAction' was needed, add its execution arm in 'execute' and its availability
//!    rule in 'availability'. Command actions need no new arm at all: 'can' and 'run' in
//!    command.rs already decide and carry them out.
//!
//! Availability is the registry's second job: an action the current state cannot carry out is
//! still listed, with the reason it is unavailable, instead of vanishing. Reasons are short
//! user-facing sentences. Dynamic entries (recent drawings, user templates) are built by
//! 'all_actions' from the window's own lists, so they need no registration at all.
use super::command::{Align2, Command, Tool};
use super::insert::InsertKind;
use super::{AppState, Modal};
use crate::boolean_ops::BooleanOp;
use crate::export::spec::ExportScope;
use crate::scene::LaneOrientation;
use rune::Tx;

/// One thing the palette can offer. Ids are stable strings ("edit.undo") so later waves can
/// target an action without depending on list order.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: String,
    pub title: String,
    pub category: String,
    /// Extra search words: synonyms, the menu name, what the button says.
    pub keywords: String,
    /// The shortcut people already know, in the app's own spelling ("Ctrl+Shift+Z").
    pub shortcut: Option<String>,
    pub kind: ActionKind,
}

impl Action {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        category: impl Into<String>,
        keywords: impl Into<String>,
        shortcut: Option<&str>,
        kind: ActionKind,
    ) -> Action {
        Action {
            id: id.into(),
            title: title.into(),
            category: category.into(),
            keywords: keywords.into(),
            shortcut: shortcut.map(str::to_owned),
            kind,
        }
    }

    fn plain(
        id: &'static str,
        title: &'static str,
        category: &'static str,
        keywords: &'static str,
        shortcut: Option<&'static str>,
        kind: ActionKind,
    ) -> Action {
        Action::new(id, title, category, keywords, shortcut, kind)
    }
}

/// How an action is carried out.
#[derive(Clone, Debug, PartialEq)]
pub enum ActionKind {
    /// Through the one command path every keystroke and toolbar press already uses.
    Command(Command),
    /// Pick a tool, the way its toolbar button and letter key do.
    Tool(Tool),
    /// Insert a fixed element kind at the pointer (database, code card, shapes).
    InsertStatic(&'static str),
    /// Pick a shape tool and insert its default size, as the letter keys do (R, O, G...).
    InsertShape(Tool),
    /// Open the structured insert dialog for lanes, ERD, table or timeline.
    ConfigureInsert(InsertKind),
    /// A saved template's slug.
    Template(String),
    /// A recent drawing by path.
    Recent(std::path::PathBuf),
    /// Insert a shape-pack stencil at the view centre.
    Stencil { pack: String, id: String },
    /// Window-level work that needs the transaction or a direct call.
    Ui(UiAction),
}

/// Window-level actions with no Command of their own. Add a variant here, one arm in
/// 'execute' and one rule in 'availability' to register a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiAction {
    /// File > Merge drawing…: merge another drawing into this one, reviewed first.
    MergeDrawing,
    /// File > Compare with…: the same review, read-only.
    CompareDrawing,
    /// File > Import document…: choose units of a PowerPoint, PDF or workbook, review, then import once.
    ImportDocument,
    New,
    ToggleImages,
    NextImage,
    PreviousImage,
    SwitchImage(usize),
    CloseImage,
    Open,
    Save,
    SaveAs,
    Export,
    Replay,
    Present,
    PresentFromSelection,
    AskAi,
    Settings,
    Help,
    /// Help > What's new: the bundled changelog, installed release and tutorials.
    WhatsNew,
    TutorialLibrary,
    GuidedTour,
    History,
    CommandPalette,
    Templates,
    Find,
    NewTemplate,
    NewDrawingFromTemplate,
    EditTemplateBoard,
    DuplicateTemplate,
    DeleteTemplate,
    NewStyle,
    OpenStyles,
    SetDefaultStyle,
    DuplicateStyle,
    EditStyleBoard,
    DeleteStyle,
    Stamps,
    ToggleLayers,
    ToggleScenes,
    ClearRegion,
    ShowQuickStart,
    StopAiJobs,
    CancelGesture,
    PresentationSettings,
    SettingsAppearance,
    ExportCurrentScene,
    Share,
    OpenProjects,
    RevealInFileManager,
    OpenExternal,
    LiveConnections,
    StopAllLiveLinks,
    /// Copy the selected diagram block or loose shapes as Mermaid source.
    CopyAsMermaid,
    /// Copy the selected diagram block or loose shapes as D2 source.
    CopyAsD2,
    /// Replace the selected loose shapes with one editable diagram block.
    DiagramBlockFromSelection,
    /// Open the searchable Shapes panel.
    Shapes,
}

/// Adds or replaces an action by id. The registration hook other features call when they build
/// their own dynamic lists; a later registration with the same id wins.
pub fn register_action(list: &mut Vec<Action>, action: Action) {
    if let Some(existing) = list.iter_mut().find(|a| a.id == action.id) {
        *existing = action;
    } else {
        list.push(action);
    }
}

/// Feature actions appended after the built-in table in `all_actions`.
pub fn extension_actions() -> Vec<Action> {
    use ActionKind::Command as C;
    vec![
        Action::plain(
            "insert.shapes",
            "Shapes…",
            "Insert",
            "shape packs stencils icons library flowchart bpmn uml c4 cloud network search",
            Some("Shift+S"),
            ActionKind::Ui(UiAction::Shapes),
        ),
        Action::plain(
            "shape.change",
            "Change shape…",
            "Shapes",
            "replace swap stencil icon shape keep connections",
            None,
            C(Command::ChangeShape),
        ),
        Action::plain(
            "components.library",
            "Components",
            "Components",
            "masters tokens styles shared library",
            Some("Ctrl+Alt+Shift+L"),
            C(Command::ComponentLibrary),
        ),
        Action::plain(
            "components.create",
            "Create component from selection",
            "Components",
            "master reusable selection",
            Some("Ctrl+Alt+Shift+M"),
            C(Command::CreateComponent),
        ),
        Action::plain(
            "collab.share",
            "Share drawing live",
            "File",
            "live share p2p collaborate link",
            None,
            ActionKind::Ui(UiAction::Share),
        ),
        Action::plain(
            "file.merge",
            "Merge drawing…",
            "File",
            "compose combine add drawing diff merge copy",
            None,
            ActionKind::Ui(UiAction::MergeDrawing),
        ),
        Action::plain(
            "file.compare",
            "Compare with…",
            "File",
            "diff compare drawings review",
            None,
            ActionKind::Ui(UiAction::CompareDrawing),
        ),
        Action::plain(
            "file.import_document",
            "Import document…",
            "File",
            "smart import import document presentation slides deck powerpoint pptx pdf spreadsheet excel xlsx sheet pages convert paste drop",
            None,
            ActionKind::Ui(UiAction::ImportDocument),
        ),
        Action::plain(
            "collab.live_connections",
            "Live connections",
            "File",
            "live connections share links persistent manage revoke pause renew",
            None,
            ActionKind::Ui(UiAction::LiveConnections),
        ),
        Action::plain(
            "collab.stop_all_links",
            "Stop all live links",
            "File",
            "stop all live links persistent pause kill switch",
            None,
            ActionKind::Ui(UiAction::StopAllLiveLinks),
        ),
        Action::plain(
            "file.open_projects",
            "Open projects",
            "File",
            "browse search favorite reveal indexed crtalo projects",
            None,
            ActionKind::Ui(UiAction::OpenProjects),
        ),
        Action::plain(
            "file.reveal_in_file_manager",
            "Reveal in file manager",
            "File",
            "show open containing folder explorer finder xdg-open",
            None,
            ActionKind::Ui(UiAction::RevealInFileManager),
        ),
        Action::plain(
            "collab.open_external",
            "Open external shared drawing",
            "File",
            "join remote live share link external",
            None,
            ActionKind::Ui(UiAction::OpenExternal),
        ),
        Action::plain(
            "element.edit_link",
            "Add / edit link…",
            "Edit",
            "link url web browser file editor open path line",
            Some("Ctrl+L"),
            C(Command::EditLink),
        ),
        Action::plain(
            "element.open_link",
            "Open link",
            "Edit",
            "open link browser file editor redirect launch",
            Some("Ctrl+Enter"),
            C(Command::OpenLink),
        ),
        Action::plain(
            "element.remove_link",
            "Remove link",
            "Edit",
            "remove clear delete unlink element",
            None,
            C(Command::RemoveLink),
        ),
        Action::plain(
            "components.insert",
            "Insert component",
            "Components",
            "place newest linked instance master",
            None,
            C(Command::InsertComponent),
        ),
        Action::plain(
            "components.update",
            "Update selected components",
            "Components",
            "refresh linked instance master",
            Some("Ctrl+Alt+Shift+U"),
            C(Command::UpdateComponents),
        ),
        Action::plain(
            "components.update-all",
            "Update all components",
            "Components",
            "refresh linked instances masters",
            Some("Ctrl+Alt+Shift+A"),
            C(Command::UpdateAllComponents),
        ),
        Action::plain(
            "components.adopt",
            "Update master from selection",
            "Components",
            "adopt instance update all",
            None,
            C(Command::AdoptComponent),
        ),
        Action::plain(
            "components.reset",
            "Reset selected components",
            "Components",
            "clear instance overrides defaults",
            None,
            C(Command::ResetComponent),
        ),
        Action::plain(
            "components.detach",
            "Detach selected components",
            "Components",
            "unlink instance keep shapes",
            Some("Ctrl+Alt+Shift+D"),
            C(Command::DetachComponent),
        ),
        Action::plain(
            "diagram.copy-mermaid",
            "Copy as Mermaid",
            "Diagram",
            "source text mermaid copy diagram block shapes selection",
            None,
            ActionKind::Ui(UiAction::CopyAsMermaid),
        ),
        Action::plain(
            "diagram.copy-d2",
            "Copy as D2",
            "Diagram",
            "source text d2 copy diagram block shapes selection",
            None,
            ActionKind::Ui(UiAction::CopyAsD2),
        ),
        Action::plain(
            "diagram.make-block",
            "Make diagram block from selection",
            "Diagram",
            "convert shapes selection into mermaid source block diagram editable",
            None,
            ActionKind::Ui(UiAction::DiagramBlockFromSelection),
        ),
    ]
}

/// The static table: every command, tool, insert and window action that exists today.
pub fn builtin_actions() -> Vec<Action> {
    use ActionKind::{
        Command as C, ConfigureInsert as CI, InsertShape as IS, InsertStatic as IK, Tool as T,
        Ui as U,
    };
    let horiz = InsertKind::Lanes(LaneOrientation::Horizontal);
    let vert = InsertKind::Lanes(LaneOrientation::Vertical);
    let list = vec![
        // File and window
        Action::plain(
            "file.new",
            "New drawing",
            "File",
            "blank fresh document create",
            Some("Ctrl+N"),
            U(UiAction::New),
        ),
        Action::plain(
            "file.open",
            "Open drawing",
            "File",
            "load file dialog recent",
            Some("Ctrl+O"),
            U(UiAction::Open),
        ),
        Action::plain(
            "view.images",
            "Toggle open images",
            "View",
            "drawings tabs panel",
            None,
            U(UiAction::ToggleImages),
        ),
        Action::plain(
            "file.next-image",
            "Next image",
            "File",
            "switch drawing tab",
            Some("Ctrl+Tab"),
            U(UiAction::NextImage),
        ),
        Action::plain(
            "file.previous-image",
            "Previous image",
            "File",
            "switch drawing tab",
            Some("Ctrl+Shift+Tab"),
            U(UiAction::PreviousImage),
        ),
        Action::plain(
            "file.close-image",
            "Close image",
            "File",
            "close current drawing tab",
            Some("Ctrl+W"),
            U(UiAction::CloseImage),
        ),
        Action::plain(
            "file.save",
            "Save drawing",
            "File",
            "keep write store",
            Some("Ctrl+S"),
            U(UiAction::Save),
        ),
        Action::plain(
            "file.save-as",
            "Save as",
            "File",
            "save copy another name file",
            Some("Ctrl+Shift+S"),
            U(UiAction::SaveAs),
        ),
        Action::plain(
            "file.export",
            "Export drawing",
            "File",
            "png svg pdf video image",
            Some("Ctrl+Shift+E"),
            U(UiAction::Export),
        ),
        Action::plain(
            "file.replay",
            "Replay drawing",
            "File",
            "watch drawn animation play",
            Some("Ctrl+R"),
            U(UiAction::Replay),
        ),
        Action::plain(
            "view.present",
            "Present",
            "View",
            "slideshow fullscreen show F5",
            Some("F5"),
            U(UiAction::Present),
        ),
        Action::plain(
            "view.present-selection",
            "Present from selection",
            "View",
            "slideshow start here F5",
            Some("Shift+F5"),
            U(UiAction::PresentFromSelection),
        ),
        Action::plain(
            "view.presentation-settings",
            "Presentation settings",
            "View",
            "slideshow notes timing transitions presenter bar intro preview scenes timing",
            None,
            U(UiAction::PresentationSettings),
        ),
        Action::plain(
            "view.inspect",
            "Quality inspector",
            "Inspect",
            "drawing quality findings text clipped overlaps contrast inspect check",
            Some("Alt+I"),
            C(Command::ToggleInspect),
        ),
        Action::plain(
            "view.inspect-next",
            "Next quality finding",
            "Inspect",
            "inspector jump next problem finding",
            Some("Alt+J"),
            C(Command::InspectNext),
        ),
        Action::plain(
            "view.inspect-prev",
            "Previous quality finding",
            "Inspect",
            "inspector jump previous problem finding",
            Some("Alt+K"),
            C(Command::InspectPrev),
        ),
        Action::plain(
            "layout.auto",
            "Auto-layout panel",
            "Layout",
            "arrange flow graph tree grid diagram layout engines preview",
            Some("Alt+Shift+L"),
            C(Command::ToggleAutoLayout),
        ),
        Action::plain(
            "layout.reroute",
            "Reroute connectors around boxes",
            "Layout",
            "routing connectors obstacles orthogonal reroute only",
            Some("Alt+Shift+R"),
            C(Command::RerouteConnectors),
        ),
        Action::plain(
            "layout.unpin-segment",
            "Release pinned segment",
            "Layout",
            "unpin release free segment connector smart grid elbow route double click",
            None,
            C(Command::UnpinSegment),
        ),
        Action::plain(
            "automation.panel",
            "Automation panel",
            "Automation",
            "scripts recipes psychoscript automation preview apply console",
            Some("Ctrl+Alt+A"),
            C(Command::ToggleAutomation),
        ),
        Action::plain(
            "automation.recipes",
            "Automation recipes",
            "Automation",
            "recipe gallery parameterized scripts preview",
            None,
            C(Command::OpenAutomationRecipes),
        ),
        Action::plain(
            "app.settings-appearance",
            "Appearance and theme settings",
            "App",
            "jump theme colours appearance settings section",
            Some("Ctrl+,"),
            U(UiAction::SettingsAppearance),
        ),
        Action::plain(
            "file.export-scene",
            "Export current scene",
            "File",
            "export scene slide picture png only this scene",
            Some("Ctrl+Shift+E"),
            U(UiAction::ExportCurrentScene),
        ),
        Action::plain(
            "ai.ask",
            "Ask AI",
            "AI",
            "prompt chat draw diagram annotate tidy opencode",
            Some("Ctrl+K"),
            U(UiAction::AskAi),
        ),
        Action::plain(
            "ai.stop",
            "Stop AI job",
            "AI",
            "cancel newest working job shift escape",
            Some("Shift+Esc"),
            U(UiAction::StopAiJobs),
        ),
        Action::plain(
            "app.settings",
            "Settings",
            "App",
            "theme model agent preferences configure",
            Some("Ctrl+,"),
            U(UiAction::Settings),
        ),
        Action::plain(
            "app.help",
            "Keyboard shortcuts",
            "App",
            "keys help reference",
            Some("?"),
            U(UiAction::Help),
        ),
        Action::plain(
            "app.whats-new",
            "What's new",
            "Help",
            "changes release notes changelog versions highlights offline",
            None,
            U(UiAction::WhatsNew),
        ),
        Action::plain(
            "app.tutorials",
            "Tutorial library",
            "Help",
            "learn examples browse offline",
            Some("F1"),
            U(UiAction::TutorialLibrary),
        ),
        Action::plain(
            "app.tour",
            "Guided tour",
            "Help",
            "first run walkthrough replay tour",
            None,
            U(UiAction::GuidedTour),
        ),
        Action::plain(
            "app.palette",
            "Command palette",
            "App",
            "commands search actions ctrl shift p",
            Some("Ctrl+Shift+P"),
            U(UiAction::CommandPalette),
        ),
        Action::plain(
            "app.quick-start",
            "Show quick starts",
            "App",
            "blank canvas start draw diagram poster",
            None,
            U(UiAction::ShowQuickStart),
        ),
        Action::plain(
            "app.cancel",
            "Cancel current drawing gesture",
            "App",
            "escape abort connector stroke draw",
            Some("Esc"),
            U(UiAction::CancelGesture),
        ),
        // Edit commands, through the one path keys and chrome already use
        Action::plain(
            "edit.undo",
            "Undo",
            "Edit",
            "revert step back",
            Some("Ctrl+Z"),
            C(Command::Undo),
        ),
        Action::plain(
            "edit.redo",
            "Redo",
            "Edit",
            "forward again step",
            Some("Ctrl+Shift+Z"),
            C(Command::Redo),
        ),
        Action::plain(
            "edit.delete",
            "Delete",
            "Edit",
            "remove selected erase",
            Some("Del"),
            C(Command::Delete),
        ),
        Action::plain(
            "edit.select-all",
            "Select all",
            "Edit",
            "everything drawing",
            Some("Ctrl+A"),
            C(Command::SelectAll),
        ),
        Action::plain(
            "edit.deselect",
            "Deselect",
            "Edit",
            "clear selection none escape",
            Some("Esc"),
            C(Command::Deselect),
        ),
        Action::plain(
            "edit.cycle-next",
            "Select next element",
            "Edit",
            "tab cycle forward order",
            Some("Tab"),
            C(Command::CycleSelection { backward: false }),
        ),
        Action::plain(
            "edit.cycle-prev",
            "Select previous element",
            "Edit",
            "shift tab cycle backward order",
            Some("Shift+Tab"),
            C(Command::CycleSelection { backward: true }),
        ),
        Action::plain(
            "edit.copy",
            "Copy",
            "Edit",
            "clipboard duplicate selection",
            Some("Ctrl+C"),
            C(Command::Copy),
        ),
        Action::plain(
            "edit.cut",
            "Cut",
            "Edit",
            "clipboard remove selection",
            Some("Ctrl+X"),
            C(Command::Cut),
        ),
        Action::plain(
            "edit.paste",
            "Paste",
            "Edit",
            "clipboard insert",
            Some("Ctrl+V"),
            C(Command::Paste),
        ),
        Action::plain(
            "edit.paste-in-place",
            "Paste in place",
            "Edit",
            "clipboard same position original",
            Some("Ctrl+Shift+V"),
            C(Command::PasteInPlace),
        ),
        Action::plain(
            "edit.paste-as",
            "Paste as…",
            "Edit",
            "clipboard table picture text code choose reading",
            None,
            C(Command::PasteAs),
        ),
        Action::plain(
            "edit.duplicate",
            "Duplicate",
            "Edit",
            "copy selection again offset",
            Some("Ctrl+D"),
            C(Command::Duplicate),
        ),
        Action::plain(
            "edit.copy-style",
            "Copy style",
            "Edit",
            "format pick stroke fill",
            Some("Ctrl+Alt+C"),
            C(Command::CopyStyle),
        ),
        Action::plain(
            "edit.paste-style",
            "Paste style",
            "Edit",
            "apply format stroke fill",
            Some("Ctrl+Alt+V"),
            C(Command::PasteStyle),
        ),
        Action::plain(
            "edit.edit-source",
            "Edit source",
            "Edit",
            "text timeline erd markdown code chart table source",
            Some("Ctrl+E"),
            C(Command::EditSource),
        ),
        Action::plain(
            "edit.edit-pin-note",
            "Edit pin note",
            "Edit",
            "numbered marker comment annotate note",
            Some("Enter"),
            C(Command::EditPinNote),
        ),
        Action::plain(
            "edit.chart-this",
            "Chart this table",
            "Edit",
            "linked chart data graph convert table to chart",
            Some("Alt+Shift+C"),
            C(Command::ChartThis),
        ),
        Action::plain(
            "edit.save-stamp",
            "Save as stamp",
            "Edit",
            "reuse selection library keep",
            Some("Ctrl+Alt+K"),
            C(Command::SaveStamp),
        ),
        Action::plain(
            "edit.renumber-pins",
            "Renumber pins",
            "Edit",
            "annotate numbers series order",
            Some("Alt+N"),
            C(Command::RenumberPins),
        ),
        Action::plain(
            "edit.stop-tracing",
            "Stop tracing picture",
            "Edit",
            "untrace restore opacity lock",
            Some("Alt+X"),
            C(Command::StopTracing),
        ),
        Action::plain(
            "edit.change-icon-look",
            "Change look",
            "Edit",
            "icon ink picture swap toggle hand drawn faithful",
            None,
            C(Command::ChangeIconLook),
        ),
        // Arrange
        Action::plain(
            "arrange.group",
            "Group",
            "Arrange",
            "combine selected together",
            Some("Ctrl+G"),
            C(Command::Group),
        ),
        Action::plain(
            "arrange.ungroup",
            "Ungroup",
            "Arrange",
            "split release combined",
            Some("Ctrl+Shift+G"),
            C(Command::Ungroup),
        ),
        Action::plain(
            "arrange.lock",
            "Lock",
            "Arrange",
            "protect prevent edits padlock",
            Some("Ctrl+Shift+L"),
            C(Command::Lock),
        ),
        Action::plain(
            "arrange.unlock",
            "Unlock",
            "Arrange",
            "allow edits padlock open",
            Some("Ctrl+Shift+L"),
            C(Command::Unlock),
        ),
        Action::plain(
            "arrange.hide",
            "Hide",
            "Arrange",
            "invisible selected eye",
            Some("Ctrl+Shift+H"),
            C(Command::Hide),
        ),
        Action::plain(
            "arrange.show",
            "Show",
            "Arrange",
            "visible hidden selected eye",
            Some("Ctrl+Shift+H"),
            C(Command::Show),
        ),
        Action::plain(
            "arrange.front",
            "Bring to front",
            "Arrange",
            "layer topmost stack order",
            Some("Ctrl+Shift+]"),
            C(Command::BringToFront),
        ),
        Action::plain(
            "arrange.forward",
            "Bring forward",
            "Arrange",
            "layer up stack order",
            Some("Ctrl+]"),
            C(Command::BringForward),
        ),
        Action::plain(
            "arrange.backward",
            "Send backward",
            "Arrange",
            "layer down stack order",
            Some("Ctrl+["),
            C(Command::SendBackward),
        ),
        Action::plain(
            "arrange.back",
            "Send to back",
            "Arrange",
            "layer bottom stack order",
            Some("Ctrl+Shift+["),
            C(Command::SendToBack),
        ),
        Action::plain(
            "arrange.align-left",
            "Align left",
            "Arrange",
            "edges line up left",
            Some("Alt+Left"),
            C(Command::Align(Align2::Left)),
        ),
        Action::plain(
            "arrange.align-right",
            "Align right",
            "Arrange",
            "edges line up right",
            Some("Alt+Right"),
            C(Command::Align(Align2::Right)),
        ),
        Action::plain(
            "arrange.align-top",
            "Align top",
            "Arrange",
            "edges line up top",
            Some("Alt+Up"),
            C(Command::Align(Align2::Top)),
        ),
        Action::plain(
            "arrange.align-bottom",
            "Align bottom",
            "Arrange",
            "edges line up bottom",
            Some("Alt+Down"),
            C(Command::Align(Align2::Bottom)),
        ),
        Action::plain(
            "arrange.align-centre-h",
            "Align centre horizontally",
            "Arrange",
            "edges middle horizontal centre",
            Some("Alt+Shift+H"),
            C(Command::Align(Align2::CenterH)),
        ),
        Action::plain(
            "arrange.align-centre-v",
            "Align centre vertically",
            "Arrange",
            "edges middle vertical centre",
            Some("Alt+Shift+V"),
            C(Command::Align(Align2::CenterV)),
        ),
        Action::plain(
            "arrange.distribute-h",
            "Distribute horizontally",
            "Arrange",
            "space evenly apart horizontal",
            Some("Alt+Shift+X"),
            C(Command::DistributeHorizontal),
        ),
        Action::plain(
            "arrange.distribute-v",
            "Distribute vertically",
            "Arrange",
            "space evenly apart vertical",
            Some("Alt+Shift+Y"),
            C(Command::DistributeVertical),
        ),
        Action::plain(
            "arrange.match-width",
            "Match width",
            "Arrange",
            "same size width equal",
            Some("Ctrl+Alt+W"),
            C(Command::MatchWidth),
        ),
        Action::plain(
            "arrange.match-height",
            "Match height",
            "Arrange",
            "same size height equal",
            Some("Ctrl+Alt+H"),
            C(Command::MatchHeight),
        ),
        Action::plain(
            "arrange.match-size",
            "Match width and height",
            "Arrange",
            "same size both equal",
            Some("Ctrl+Alt+M"),
            C(Command::MatchSize),
        ),
        Action::plain(
            "arrange.flip-h",
            "Flip horizontally",
            "Arrange",
            "mirror left right reverse",
            Some("Shift+H"),
            C(Command::FlipHorizontal),
        ),
        Action::plain(
            "arrange.flip-v",
            "Flip vertically",
            "Arrange",
            "mirror up down reverse",
            Some("Shift+V"),
            C(Command::FlipVertical),
        ),
        Action::plain(
            "arrange.nudge-left",
            "Nudge left",
            "Arrange",
            "move small step nudges",
            Some("Left"),
            C(Command::Nudge { dx: -1.0, dy: 0.0 }),
        ),
        Action::plain(
            "arrange.nudge-right",
            "Nudge right",
            "Arrange",
            "move small step nudges",
            Some("Right"),
            C(Command::Nudge { dx: 1.0, dy: 0.0 }),
        ),
        Action::plain(
            "arrange.nudge-up",
            "Nudge up",
            "Arrange",
            "move small step nudges",
            Some("Up"),
            C(Command::Nudge { dx: 0.0, dy: -1.0 }),
        ),
        Action::plain(
            "arrange.nudge-down",
            "Nudge down",
            "Arrange",
            "move small step nudges",
            Some("Down"),
            C(Command::Nudge { dx: 0.0, dy: 1.0 }),
        ),
        Action::plain(
            "arrange.insert-lane-before",
            "Insert lane before",
            "Arrange",
            "swimlane above left stack",
            Some("Alt+Shift+Enter"),
            C(Command::InsertLane { after: false }),
        ),
        Action::plain(
            "arrange.insert-lane-after",
            "Insert lane after",
            "Arrange",
            "swimlane below right stack",
            Some("Alt+Enter"),
            C(Command::InsertLane { after: true }),
        ),
        Action::plain(
            "arrange.move-lane-earlier",
            "Move lane earlier",
            "Arrange",
            "swimlane up left order stack",
            None,
            C(Command::MoveLane { later: false }),
        ),
        Action::plain(
            "arrange.move-lane-later",
            "Move lane later",
            "Arrange",
            "swimlane down right order stack",
            None,
            C(Command::MoveLane { later: true }),
        ),
        Action::plain(
            "arrange.boolean-union",
            "Union shapes",
            "Arrange",
            "boolean combine merge shapes union",
            Some("Alt+Shift+U"),
            C(Command::Boolean(BooleanOp::Union)),
        ),
        Action::plain(
            "arrange.boolean-intersect",
            "Intersect shapes",
            "Arrange",
            "boolean overlap common shapes intersect",
            Some("Alt+Shift+I"),
            C(Command::Boolean(BooleanOp::Intersect)),
        ),
        Action::plain(
            "arrange.boolean-subtract",
            "Subtract shapes",
            "Arrange",
            "boolean cut away shapes subtract difference",
            Some("Alt+Shift+S"),
            C(Command::Boolean(BooleanOp::Subtract)),
        ),
        Action::plain(
            "arrange.boolean-xor",
            "XOR shapes",
            "Arrange",
            "boolean exclusive shapes xor",
            Some("Alt+Shift+O"),
            C(Command::Boolean(BooleanOp::Xor)),
        ),
        // View
        Action::plain(
            "view.fit",
            "Fit drawing in window",
            "View",
            "zoom whole content frame show all",
            Some("Shift+1"),
            C(Command::Fit { selection: false }),
        ),
        Action::plain(
            "view.fit-selection",
            "Fit selection in window",
            "View",
            "zoom frame selected only",
            Some("Shift+2"),
            C(Command::Fit { selection: true }),
        ),
        Action::plain(
            "view.zoom-in",
            "Zoom in",
            "View",
            "magnify bigger",
            Some("Ctrl+="),
            C(Command::ZoomBy(1.2)),
        ),
        Action::plain(
            "view.zoom-out",
            "Zoom out",
            "View",
            "smaller shrink",
            Some("Ctrl+-"),
            C(Command::ZoomBy(1.0 / 1.2)),
        ),
        Action::plain(
            "view.zoom-100",
            "Zoom to 100 percent",
            "View",
            "actual size reset",
            Some("Ctrl+0"),
            C(Command::ZoomTo(1.0)),
        ),
        Action::plain(
            "view.minimap",
            "Toggle minimap",
            "View",
            "overview map thumbnail small",
            Some("Alt+M"),
            C(Command::ToggleMinimap),
        ),
        Action::plain(
            "view.smart-snap",
            "Toggle smart snap",
            "View",
            "snapping guides spacing neighbours magnet alignment guides",
            Some("Alt+Shift+N"),
            C(Command::ToggleSmartSnap),
        ),
        Action::plain(
            "view.hold-to-shape",
            "Toggle hold to shape",
            "Drawing",
            "hold shape recognize snap line rect ellipse circle oval triangle diamond pen",
            Some("Alt+Shift+G"),
            C(Command::ToggleHoldToShape),
        ),
        Action::plain(
            "drawing.pen-pressure",
            "Toggle pen pressure",
            "Drawing",
            "stylus tablet pressure tilt width sensitivity",
            None,
            C(Command::TogglePenPressure),
        ),
        Action::plain(
            "drawing.stroke-smoothing",
            "Toggle stroke smoothing",
            "Drawing",
            "smooth rounded spline raw polyline freehand pen",
            None,
            C(Command::ToggleStrokeSmoothing),
        ),
        Action::plain(
            "drawing.animate-flow",
            "Toggle flow & effect animation",
            "Drawing",
            "flow effect particles moving dots arrows connectors animation motion setting glow trace",
            None,
            C(Command::ToggleAnimateFlow),
        ),
        Action::plain(
            "edit.add-flow",
            "Add flow to selected connectors",
            "Edit",
            "flow animate particles moving dots dashes comet pulse arrows connectors",
            None,
            C(Command::AddConnectorFlow),
        ),
        Action::plain(
            "edit.add-effect-glow",
            "Add glow effect to selection",
            "Edit",
            "effect glow halo pulse highlight animate",
            None,
            C(Command::AddGlowEffect),
        ),
        Action::plain(
            "edit.add-effect-trace",
            "Add self-draw trace to selection",
            "Edit",
            "effect trace draw self-draw spiral freehand animate",
            None,
            C(Command::AddTraceEffect),
        ),
        Action::plain(
            "edit.clear-effects",
            "Clear effects from selection",
            "Edit",
            "effect clear remove glow trace orbit ripple boil breathe float",
            None,
            C(Command::ClearEffects),
        ),
        Action::plain(
            "view.layers",
            "Toggle Layers panel",
            "View",
            "objects list order panel",
            Some("Shift+L"),
            U(UiAction::ToggleLayers),
        ),
        Action::plain(
            "view.scenes",
            "Toggle Scenes layer",
            "View",
            "slides areas presentation layer",
            Some("Shift+X"),
            U(UiAction::ToggleScenes),
        ),
        Action::plain(
            "view.history",
            "History panel",
            "View",
            "versions saved named timeline",
            Some("Ctrl+H"),
            U(UiAction::History),
        ),
        Action::plain(
            "view.clear-region",
            "Clear marked region",
            "View",
            "region tidy AI scope unmark",
            Some("Esc"),
            U(UiAction::ClearRegion),
        ),
        // Canvas search and templates (the palette's own modes)
        Action::plain(
            "canvas.find",
            "Find in drawing",
            "Find",
            "search text replace labels notes words",
            Some("Ctrl+F"),
            U(UiAction::Find),
        ),
        Action::plain(
            "canvas.templates",
            "Templates",
            "Templates",
            "template board starter canvas reusable library",
            None,
            U(UiAction::Templates),
        ),
        Action::plain(
            "canvas.template-new",
            "New template…",
            "Templates",
            "template board blank canvas create make",
            None,
            U(UiAction::NewTemplate),
        ),
        Action::plain(
            "canvas.template-new-drawing",
            "New drawing from template",
            "Templates",
            "template start blank canvas untitled open",
            None,
            U(UiAction::NewDrawingFromTemplate),
        ),
        Action::plain(
            "canvas.template-edit",
            "Edit template board",
            "Templates",
            "template board edit open change",
            None,
            U(UiAction::EditTemplateBoard),
        ),
        Action::plain(
            "canvas.template-duplicate",
            "Duplicate template",
            "Templates",
            "template copy fork board make editable",
            None,
            U(UiAction::DuplicateTemplate),
        ),
        Action::plain(
            "canvas.template-delete",
            "Delete template",
            "Templates",
            "template remove delete",
            None,
            U(UiAction::DeleteTemplate),
        ),
        // Styles: the palette's Styles mode, and the commands that act on a style (style_ui.rs)
        Action::plain(
            "canvas.style-new",
            "New style…",
            "Styles",
            "style look guide board starter draw ai create make",
            None,
            U(UiAction::NewStyle),
        ),
        Action::plain(
            "canvas.styles",
            "Styles",
            "Styles",
            "style look guide list default browse ai",
            None,
            U(UiAction::OpenStyles),
        ),
        Action::plain(
            "canvas.style-default",
            "Set default style",
            "Styles",
            "style default set choose make ask agent ai use",
            None,
            U(UiAction::SetDefaultStyle),
        ),
        Action::plain(
            "canvas.style-duplicate",
            "Duplicate style",
            "Styles",
            "style copy fork board default make editable",
            None,
            U(UiAction::DuplicateStyle),
        ),
        Action::plain(
            "canvas.style-edit",
            "Edit style board",
            "Styles",
            "style board edit open rename examples notes",
            None,
            U(UiAction::EditStyleBoard),
        ),
        Action::plain(
            "canvas.style-delete",
            "Delete style",
            "Styles",
            "style remove delete folder",
            None,
            U(UiAction::DeleteStyle),
        ),
        // Tools: pick
        Action::plain(
            "tool.select",
            "Select tool",
            "Tools",
            "pointer arrow move objects",
            Some("V"),
            T(Tool::Select),
        ),
        Action::plain(
            "tool.hand",
            "Hand tool",
            "Tools",
            "pan move canvas drag view",
            Some("H"),
            T(Tool::Hand),
        ),
        Action::plain(
            "tool.pen",
            "Pen tool",
            "Tools",
            "draw sketch freehand ink",
            Some("P"),
            T(Tool::Pen),
        ),
        Action::plain(
            "tool.highlighter",
            "Highlighter tool",
            "Tools",
            "marker translucent thick highlight",
            Some("M"),
            T(Tool::Highlighter),
        ),
        Action::plain(
            "tool.eraser",
            "Eraser tool",
            "Tools",
            "rub out remove strokes",
            Some("E"),
            T(Tool::Eraser),
        ),
        Action::plain(
            "tool.line",
            "Line tool",
            "Tools",
            "straight connector draw",
            Some("L"),
            T(Tool::Line),
        ),
        Action::plain(
            "tool.arrow",
            "Arrow tool",
            "Tools",
            "connector bound points direction",
            Some("A"),
            T(Tool::Arrow),
        ),
        Action::plain(
            "tool.pin",
            "Pin tool",
            "Tools",
            "numbered marker annotate point",
            Some("N"),
            T(Tool::Pin),
        ),
        Action::plain(
            "tool.callout",
            "Callout tool",
            "Tools",
            "note arrow annotate label drag",
            Some("K"),
            T(Tool::Callout),
        ),
        Action::plain(
            "tool.laser",
            "Laser pointer tool",
            "Tools",
            "present trail point show",
            Some("Q"),
            T(Tool::Laser),
        ),
        Action::plain(
            "tool.eyedropper",
            "Eyedropper tool",
            "Tools",
            "pick colour sample",
            Some("Y"),
            T(Tool::Eyedropper),
        ),
        Action::plain(
            "tool.region",
            "Region tool",
            "Tools",
            "mark area tidy AI rectangle scope",
            Some("Z"),
            T(Tool::Region),
        ),
        Action::plain(
            "tool.scene",
            "Scene tool",
            "Tools",
            "frame slides presentation camera area",
            Some("X"),
            T(Tool::Scene),
        ),
        Action::plain(
            "tool.stamps",
            "Stamps library",
            "Tools",
            "saved reuse place popover",
            Some("B"),
            U(UiAction::Stamps),
        ),
        // Tools: insert the default size at the pointer, as the letter keys do
        Action::plain(
            "insert.rectangle",
            "Insert rectangle",
            "Insert",
            "box shape draw",
            Some("R"),
            IS(Tool::Rect),
        ),
        Action::plain(
            "insert.ellipse",
            "Insert ellipse",
            "Insert",
            "oval circle shape draw",
            Some("O"),
            IS(Tool::Ellipse),
        ),
        Action::plain(
            "insert.diamond",
            "Insert diamond",
            "Insert",
            "decision shape draw",
            Some("G"),
            IS(Tool::Diamond),
        ),
        Action::plain(
            "insert.triangle",
            "Insert triangle",
            "Insert",
            "triangle shape draw",
            Some("U"),
            IS(Tool::Triangle),
        ),
        Action::plain(
            "insert.sticky",
            "Insert sticky note",
            "Insert",
            "note yellow reminder",
            Some("S"),
            IS(Tool::Sticky),
        ),
        Action::plain(
            "insert.frame",
            "Insert frame",
            "Insert",
            "group border area section",
            Some("F"),
            IS(Tool::Frame),
        ),
        Action::plain(
            "insert.code",
            "Insert code card",
            "Insert",
            "source snippet text monospace",
            Some("Backtick"),
            IK("code"),
        ),
        Action::plain(
            "insert.text",
            "Insert text",
            "Insert",
            "label words type write",
            Some("T"),
            IS(Tool::Text),
        ),
        Action::plain(
            "insert.database",
            "Insert database cylinder",
            "Insert",
            "storage barrel diagram",
            Some("Shift+D"),
            IK("database"),
        ),
        Action::plain(
            "insert.image",
            "Insert image",
            "Insert",
            "picture file photo import",
            Some("I"),
            C(Command::ImportImage),
        ),
        Action::plain(
            "insert.lanes-h",
            "Horizontal swimlanes",
            "Insert",
            "lanes rows diagram teams stages",
            Some("Alt+H"),
            CI(horiz),
        ),
        Action::plain(
            "insert.lanes-v",
            "Vertical swimlanes",
            "Insert",
            "lanes columns diagram teams stages",
            Some("Alt+V"),
            CI(vert),
        ),
        Action::plain(
            "insert.erd",
            "ERD table",
            "Insert",
            "entity fields database schema diagram",
            Some("Shift+E"),
            CI(InsertKind::Erd),
        ),
        Action::plain(
            "insert.table",
            "Table",
            "Insert",
            "grid rows columns ordinary",
            Some("Shift+T"),
            CI(InsertKind::Table),
        ),
        Action::plain(
            "insert.timeline",
            "Timeline",
            "Insert",
            "schedule tracks lanes events plan",
            Some("Alt+T"),
            CI(InsertKind::Timeline),
        ),
        Action::plain(
            "insert.chart",
            "Chart",
            "Insert",
            "bar line data graph values",
            Some("Alt+C"),
            IK("chart-insert"),
        ),
        Action::plain(
            "insert.markdown",
            "Markdown note",
            "Insert",
            "note card rich text write",
            Some("Shift+M"),
            IK("markdown-insert"),
        ),
    ];
    // Scripts are an agent surface for now: the Automation palette actions stay
    // listed only while SHOW_AUTOMATION_UI exposes them (see automation.rs).
    // The internal commands and panel code stay intact either way; the editor
    // shortcut is hidden with the rest of the UI while the flag is false.
    let mut list = list;
    if !crate::app::automation::SHOW_AUTOMATION_UI {
        list.retain(|a| a.id != "automation.panel" && a.id != "automation.recipes");
    }
    list
}

/// Every action the palette offers now: the static table, later waves' extensions, built-in
/// and user templates, and recent drawings that still exist (missing ones are listed too, with
/// a disabled reason, so a stale recent is visible rather than silently gone).
pub fn all_actions(s: &AppState) -> Vec<Action> {
    let mut list = builtin_actions();
    for index in 0..s.image_count().min(9) {
        let number = index + 1;
        list.push(Action::new(
            format!("file.image-{number}"),
            format!("Switch to image {number}"),
            "File",
            "jump drawing tab",
            Some(&format!("Ctrl+{number}")),
            ActionKind::Ui(UiAction::SwitchImage(index)),
        ));
    }
    for extra in extension_actions() {
        register_action(&mut list, extra);
    }
    {
        let mut slot = s.shapes_registry.borrow_mut();
        if slot.is_none() {
            *slot = Some(crate::packs::Registry::load());
        }
    }
    let shapes_registry = s.shapes_registry.borrow();
    if let Some(registry) = shapes_registry.as_ref() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        s.shapes_panel.registry_version.hash(&mut hasher);
        for pack in registry.packs() {
            pack.meta.id.hash(&mut hasher);
            pack.meta.version.hash(&mut hasher);
            pack.enabled.hash(&mut hasher);
            pack.shapes.len().hash(&mut hasher);
        }
        let cache_key = hasher.finish();
        let cached = s
            .command_palette
            .stencil_actions_cache
            .borrow()
            .as_ref()
            .filter(|(k, _)| *k == cache_key)
            .map(|(_, actions)| actions.clone());
        let stencil_actions = match cached {
            Some(actions) => actions,
            None => {
                let mut built = Vec::new();
                for pack in registry.packs() {
                    if !pack.enabled {
                        continue;
                    }
                    for shape in &pack.shapes {
                        if shape.kind == crate::packs::format::ShapeType::Component {
                            continue;
                        }
                        let category = shape
                            .category
                            .as_deref()
                            .and_then(|id| {
                                pack.meta
                                    .categories
                                    .iter()
                                    .find(|c| c.id == id)
                                    .map(|c| c.name.clone())
                            })
                            .unwrap_or_default();
                        let keywords = format!(
                            "shape stencil pack icon {} {} {}",
                            pack.meta.name,
                            category,
                            shape.keywords.join(" ")
                        );
                        built.push(Action::new(
                            format!("shape.{}.{}", pack.meta.id, shape.id),
                            shape.name.clone(),
                            "Shapes",
                            keywords,
                            None,
                            ActionKind::Stencil {
                                pack: pack.meta.id.clone(),
                                id: shape.id.clone(),
                            },
                        ));
                    }
                }
                *s.command_palette.stencil_actions_cache.borrow_mut() =
                    Some((cache_key, built.clone()));
                built
            }
        };
        list.extend(stencil_actions);
    }
    drop(shapes_registry);
    for user in &s.user_templates {
        list.push(Action::new(
            format!("template.{}", user.slug),
            format!("Paste template: {}", user.name),
            "Templates",
            format!("saved reusable starter {} elements", user.elements),
            None,
            ActionKind::Template(user.slug.clone()),
        ));
    }
    for item in &s.recents.files {
        let name = super::files::recent_name(item);
        list.push(Action::new(
            format!("recent:{}", item.path.display()),
            format!("Open recent: {}", name),
            "Recent",
            item.path.display().to_string(),
            None,
            ActionKind::Recent(item.path.clone()),
        ));
    }
    list
}

/// Availability of an action right now: Ok when it can run, otherwise the short reason shown
/// in the palette and status line.
pub fn availability(s: &AppState, action: &Action) -> Result<(), String> {
    if s.presenting() {
        return Err("While presenting".into());
    }
    if s.gesture.is_some() {
        match &action.kind {
            ActionKind::Command(Command::SelectTool(_)) => {}
            _ => return Err("While drawing".into()),
        }
    }
    let busy_modal = s.modal != Modal::None && s.modal != Modal::CommandPalette;
    match &action.kind {
        ActionKind::Command(command) => {
            if busy_modal {
                return Err("Close the current dialog first".into());
            }
            if s.can(command) && command_reason(s, command).is_none() {
                return Ok(());
            }
            Err(command_reason(s, command).unwrap_or_else(|| "Not available right now".into()))
        }
        ActionKind::Stencil { pack, id } => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if let Some(message) = crate::scene::read_only_refusal(&s.store.document) {
                Err(message)
            } else {
                let reg = s.shapes_registry.borrow();
                let available = reg.as_ref().is_some_and(|reg| {
                    reg.packs().iter().any(|p| {
                        p.enabled
                            && p.meta.id == *pack
                            && p.shapes.iter().any(|shape| {
                                shape.id == *id
                                    && shape.kind != crate::packs::format::ShapeType::Component
                            })
                    })
                });
                if available {
                    Ok(())
                } else {
                    Err("That shape pack is not enabled".into())
                }
            }
        }
        ActionKind::Tool(_)
        | ActionKind::InsertStatic(_)
        | ActionKind::InsertShape(_)
        | ActionKind::ConfigureInsert(_) => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if let Some(message) = crate::scene::read_only_refusal(&s.store.document) {
                Err(message)
            } else {
                Ok(())
            }
        }
        ActionKind::Template(_) => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if let Some(message) = crate::scene::read_only_refusal(&s.store.document) {
                Err(message)
            } else {
                Ok(())
            }
        }
        ActionKind::Recent(path) => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if path.is_file() {
                Ok(())
            } else {
                Err("That drawing no longer exists".into())
            }
        }
        ActionKind::Ui(ui) => ui_availability(s, *ui),
    }
}

fn ui_availability(s: &AppState, ui: UiAction) -> Result<(), String> {
    let busy_modal = s.modal != Modal::None && s.modal != Modal::CommandPalette;
    match ui {
        // Import explains an unavailable build itself, rather than offering an action that cannot run.
        UiAction::ImportDocument => {
            if !s.doc_import.backend.available() {
                Err(super::doc_import::bridge::UNAVAILABLE_REASON.into())
            } else if busy_modal {
                Err("Close the current dialog first".into())
            } else {
                Ok(())
            }
        }
        UiAction::NextImage | UiAction::PreviousImage if s.image_count() < 2 => {
            Err("Only one image open".into())
        }
        UiAction::CopyAsMermaid | UiAction::CopyAsD2 => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else {
                crate::diagram::print::can_copy_as(s)
            }
        }
        UiAction::DiagramBlockFromSelection => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if let Some(message) = crate::scene::read_only_refusal(&s.store.document) {
                Err(message)
            } else {
                crate::diagram::print::can_make_block(s)
            }
        }
        UiAction::ToggleImages
        | UiAction::NextImage
        | UiAction::PreviousImage
        | UiAction::SwitchImage(_)
        | UiAction::CloseImage
        | UiAction::New
        | UiAction::Open
        | UiAction::OpenProjects
        | UiAction::OpenExternal
        | UiAction::MergeDrawing
        | UiAction::CompareDrawing
        | UiAction::Share
        | UiAction::LiveConnections
        | UiAction::StopAllLiveLinks
        | UiAction::Settings
        | UiAction::SettingsAppearance
        | UiAction::Help
        | UiAction::WhatsNew
        | UiAction::TutorialLibrary
        | UiAction::GuidedTour
        | UiAction::CommandPalette
        | UiAction::Templates
        | UiAction::ShowQuickStart => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else {
                Ok(())
            }
        }
        UiAction::RevealInFileManager => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if s.file.is_none() {
                Err("Save this drawing first to reveal it in the file manager".into())
            } else {
                Ok(())
            }
        }
        UiAction::Save | UiAction::SaveAs | UiAction::Export | UiAction::History => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if let Some(message) = crate::scene::read_only_refusal(&s.store.document) {
                Err(message)
            } else {
                Ok(())
            }
        }
        UiAction::Replay
        | UiAction::AskAi
        | UiAction::Shapes
        | UiAction::Stamps
        | UiAction::ToggleLayers
        | UiAction::ToggleScenes
        | UiAction::ClearRegion => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else {
                Ok(())
            }
        }
        UiAction::Present | UiAction::PresentFromSelection => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if s.store.document.elements.is_empty() {
                Err("Nothing to present yet".into())
            } else {
                Ok(())
            }
        }
        UiAction::Find => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if s.store.document.elements.is_empty() {
                Err("The drawing is empty".into())
            } else {
                Ok(())
            }
        }
        UiAction::NewTemplate => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else {
                Ok(())
            }
        }
        UiAction::NewDrawingFromTemplate
        | UiAction::EditTemplateBoard
        | UiAction::DeleteTemplate => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if !s.has_editable_template() {
                Err("No templates yet: choose New template… first".into())
            } else {
                Ok(())
            }
        }
        UiAction::DuplicateTemplate => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if !s.has_editable_template() && s.template_bar.board.is_none() {
                Err("No templates yet: choose New template… first".into())
            } else {
                Ok(())
            }
        }
        UiAction::NewStyle
        | UiAction::OpenStyles
        | UiAction::DuplicateStyle
        | UiAction::SetDefaultStyle => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else {
                Ok(())
            }
        }
        UiAction::EditStyleBoard | UiAction::DeleteStyle => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if !s.has_person_style() {
                Err("No styles yet: choose New style… first".into())
            } else {
                Ok(())
            }
        }
        UiAction::PresentationSettings => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else {
                Ok(())
            }
        }
        UiAction::ExportCurrentScene => {
            if busy_modal {
                Err("Close the current dialog first".into())
            } else if let Some(message) = crate::scene::read_only_refusal(&s.store.document) {
                Err(message)
            } else if current_scene_id(s).is_none() {
                Err("No scenes to export".into())
            } else if s.working_jobs() > 0 {
                Err("Wait for the AI job to finish".into())
            } else {
                Ok(())
            }
        }
        UiAction::StopAiJobs => {
            if s.working_jobs() > 0 {
                Ok(())
            } else {
                Err("No AI job is working".into())
            }
        }
        UiAction::CancelGesture => {
            if s.gesture.is_some() {
                Ok(())
            } else {
                Err("Nothing is being drawn".into())
            }
        }
    }
}

/// Why a Command cannot run now, for the palette's greyed rows. Only consulted when 'can'
/// says no (or for a couple of commands whose no-op 'can' would otherwise look enabled).
fn command_reason(s: &AppState, command: &Command) -> Option<String> {
    let doc = &s.store.document;
    let selected: Vec<&crate::scene::Element> = s
        .selected
        .iter()
        .filter_map(|id| doc.elements.iter().find(|e| &e.id == id))
        .collect();
    let unlocked = selected.iter().filter(|e| !e.locked).count();
    let locked = selected.iter().filter(|e| e.locked).count();
    let no_selection = || Some("Nothing selected".to_owned());
    match command {
        Command::Undo => (!s.store.can_undo()).then(|| "Nothing to undo".to_owned()),
        Command::Redo => (!s.store.can_redo()).then(|| "Nothing to redo".to_owned()),
        Command::Delete | Command::Copy | Command::Cut | Command::Duplicate => {
            if selected.is_empty() {
                no_selection()
            } else if matches!(command, Command::Delete | Command::Cut | Command::Duplicate)
                && unlocked == 0
            {
                Some("Selected elements are locked".into())
            } else {
                None
            }
        }
        Command::Deselect => selected.is_empty().then(|| "Nothing selected".to_owned()),
        Command::SelectAll | Command::CycleSelection { .. } => doc
            .elements
            .is_empty()
            .then(|| "The drawing is empty".to_owned()),
        Command::Lock => {
            if selected.is_empty() {
                no_selection()
            } else if unlocked == 0 {
                Some("Selected elements are already locked".into())
            } else {
                None
            }
        }
        Command::Unlock => {
            if selected.is_empty() {
                no_selection()
            } else if locked == 0 {
                Some("No selected element is locked".into())
            } else {
                None
            }
        }
        Command::Hide => {
            if selected.iter().any(|e| !e.hidden && e.kind != "scene") {
                None
            } else if selected.is_empty() {
                no_selection()
            } else {
                Some("Selected elements are already hidden".into())
            }
        }
        Command::Show => {
            if selected.iter().any(|e| e.hidden && e.kind != "scene") {
                None
            } else if selected.is_empty() {
                no_selection()
            } else {
                Some("No selected element is hidden".into())
            }
        }
        Command::Align(_) => (unlocked < 2).then(|| {
            if selected.len() < 2 {
                "Select at least two elements".into()
            } else {
                "Selected elements are locked".into()
            }
        }),
        Command::DistributeHorizontal | Command::DistributeVertical => (unlocked < 3).then(|| {
            if selected.len() < 3 {
                "Select at least three elements".into()
            } else {
                "Selected elements are locked".into()
            }
        }),
        Command::Group => (selected.len() < 2).then(|| {
            if selected.is_empty() {
                "Nothing selected".into()
            } else {
                "Select at least two elements".into()
            }
        }),
        Command::Ungroup => (!selected.iter().any(|e| e.group.is_some())).then(|| {
            if selected.is_empty() {
                "Nothing selected".into()
            } else {
                "No selected element is grouped".into()
            }
        }),
        Command::MatchWidth
        | Command::MatchHeight
        | Command::MatchSize
        | Command::FlipHorizontal
        | Command::FlipVertical => {
            if selected.is_empty() {
                no_selection()
            } else if unlocked == 0 {
                Some("Selected elements are locked".into())
            } else if matches!(
                command,
                Command::MatchWidth | Command::MatchHeight | Command::MatchSize
            ) && selected.len() < 2
            {
                Some("Select at least two elements".into())
            } else {
                None
            }
        }
        Command::Nudge { .. } => {
            if selected.is_empty() {
                no_selection()
            } else if unlocked == 0 {
                Some("Selected elements are locked".into())
            } else {
                None
            }
        }
        Command::EditSource => (!s.can_edit_source())
            .then(|| "Select a timeline, ERD table, Markdown, code, chart or table".into()),
        Command::EditPinNote => {
            let has_pin = selected.iter().any(|e| e.pin && !e.locked);
            (!has_pin).then(|| "Select a pin".to_owned())
        }
        Command::ChartThis => (!s.can_chart_this()).then(|| "Select an ordinary table".to_owned()),
        Command::SaveStamp => selected.is_empty().then(|| "Nothing selected".to_owned()),
        Command::ComponentLibrary => None,
        Command::CreateComponent => (!s.can_create_component())
            .then(|| "Select unlocked shapes to make a component".to_owned()),
        Command::InsertComponent => doc
            .components
            .is_empty()
            .then(|| "Create a component master first".to_owned()),
        Command::UpdateComponents
        | Command::ResetComponent
        | Command::DetachComponent
        | Command::AdoptComponent => {
            (!s.has_selected_instance()).then(|| "Select a linked component instance".to_owned())
        }
        Command::UpdateAllComponents => (!s.has_updatable_instance())
            .then(|| "No linked component instances to update".to_owned()),
        Command::RenumberPins => (!super::annotate::renumber_applies(doc, &s.selected))
            .then(|| "Select a pin or picture".to_owned()),
        Command::StopTracing => {
            (!s.selected_picture_traced()).then(|| "Select a traced picture".to_owned())
        }
        Command::ChangeIconLook => {
            (!s.can_change_icon_look()).then(|| "Select an unlocked icon".to_owned())
        }
        Command::ChangeShape => (!s.can_change_shape())
            .then(|| "Select an unlocked shape, rect, ellipse, diamond or icon".to_owned()),
        Command::InsertLane { .. } | Command::MoveLane { .. } => {
            (!s.can(command)).then(|| "Select a lane".to_owned())
        }
        Command::BringToFront
        | Command::BringForward
        | Command::SendToBack
        | Command::SendBackward => {
            if selected.is_empty() {
                no_selection()
            } else {
                (!s.can(command)).then_some("Cannot move the order further".into())
            }
        }
        Command::CopyStyle | Command::PasteStyle => {
            if selected.is_empty() {
                no_selection()
            } else if unlocked == 0 {
                Some("Selected elements are locked".into())
            } else {
                None
            }
        }
        Command::Fit { selection } => {
            if *selection && selected.is_empty() {
                Some("Nothing selected".into())
            } else if doc.elements.is_empty() {
                Some("The drawing is empty".into())
            } else {
                None
            }
        }
        Command::SelectTool(_)
        | Command::Insert
        | Command::OpenText
        | Command::ImportImage
        | Command::Paste
        | Command::PasteInPlace
        | Command::PasteAs
        | Command::ZoomTo(_)
        | Command::ZoomBy(_)
        | Command::ToggleMinimap
        | Command::ToggleSmartSnap
        | Command::ToggleHoldToShape
        | Command::TogglePenPressure
        | Command::ToggleStrokeSmoothing
        | Command::ToggleAnimateFlow
        | Command::ToggleInspect => None,
        Command::AddConnectorFlow => {
            if selected.is_empty() {
                no_selection()
            } else if !selected
                .iter()
                .any(|e| !e.locked && matches!(e.kind.as_str(), "line" | "arrow"))
            {
                Some("Select a connector".into())
            } else {
                None
            }
        }
        Command::AddGlowEffect | Command::AddTraceEffect => {
            if selected.is_empty() {
                no_selection()
            } else if !selected.iter().any(|e| !e.locked && e.kind != "scene") {
                Some("Select an element".into())
            } else {
                None
            }
        }
        Command::ClearEffects => {
            if selected.is_empty() {
                no_selection()
            } else if !selected
                .iter()
                .any(|e| !e.locked && e.kind != "scene" && e.style.effect.is_some())
            {
                Some("No effect on selection".into())
            } else {
                None
            }
        }
        Command::Boolean(_) => (!s.can_boolean()).then(|| {
            if selected.len() < 2 {
                "Select at least two closed shapes".into()
            } else {
                "Select at least two unlocked closed shapes".into()
            }
        }),
        Command::InspectNext | Command::InspectPrev => {
            if !s.inspect.open {
                Some("Open the quality inspector first (Alt+I)".into())
            } else if s.inspect_filtered().is_empty() {
                Some("No findings in the current inspector filter".into())
            } else {
                None
            }
        }
        Command::ToggleAutoLayout => {
            (s.versions.preview.is_some()).then(|| "Close the version preview first".into())
        }
        Command::RerouteConnectors => (!s.can_reroute_connectors()).then(|| {
            if s.versions.preview.is_some() {
                "Close the version preview first".into()
            } else {
                "No bound connectors to reroute".into()
            }
        }),
        Command::UnpinSegment => {
            if selected.is_empty() {
                Some("Nothing selected".into())
            } else if selected.iter().any(|e| e.locked) {
                Some("Selected elements are locked".into())
            } else {
                (!s.can_unpin_segment()).then(|| "Select a connector with a pinned segment".into())
            }
        }
        Command::ToggleAutomation | Command::OpenAutomationRecipes => s
            .presenting()
            .then(|| "Close the presentation first".into()),
        Command::EditLink => {
            if selected.len() != 1 {
                Some("Select a single element".into())
            } else if selected.iter().any(|e| e.locked) {
                Some("Unlock this element first".into())
            } else {
                None
            }
        }
        Command::OpenLink => {
            if selected.len() != 1 {
                Some("Select a single element".into())
            } else if !s.can_open_link() {
                Some("Selected element has no link".into())
            } else {
                None
            }
        }
        Command::RemoveLink => {
            if !s.can_remove_link() {
                Some("Select an unlocked element with a link".into())
            } else {
                None
            }
        }
    }
}

/// Carries out an action. The palette closes itself before calling this, so handlers see the
/// canvas, not the dialog. Safe to call when unavailable: the underlying calls no-op.
pub fn execute(s: &mut AppState, action: &Action, tx: &mut Tx) {
    match &action.kind {
        ActionKind::Command(command) => {
            let command = command.clone();
            s.run(command, tx);
        }
        ActionKind::Tool(tool) => {
            let tool = *tool;
            s.run(Command::SelectTool(tool), tx);
        }
        ActionKind::InsertStatic(kind) => match *kind {
            "chart-insert" => s.insert_chart(),
            "markdown-insert" => s.insert_markdown(),
            other => s.insert(other),
        },
        ActionKind::InsertShape(tool) => {
            let tool = *tool;
            if tool == Tool::Text {
                s.run(Command::SelectTool(Tool::Text), tx);
                s.run(Command::OpenText, tx);
            } else {
                s.run(Command::SelectTool(tool), tx);
                s.run(Command::Insert, tx);
            }
        }
        ActionKind::ConfigureInsert(kind) => {
            let kind = *kind;
            s.configure_insert(kind);
        }
        ActionKind::Template(slug) => {
            let slug = slug.clone();
            s.insert_user_template(&slug);
            s.status = "Template pasted".into();
        }
        ActionKind::Recent(path) => {
            let path = path.clone();
            s.open_recent(path);
        }
        ActionKind::Stencil { pack, id } => {
            let (pack, id) = (pack.clone(), id.clone());
            s.insert_stencil_at_view_centre(&pack, &id);
        }
        ActionKind::Ui(ui) => execute_ui(s, *ui, tx),
    }
}

/// The scene "Export current scene" scopes to: the selected scene when there is one, else
/// the scene the Presentation settings preview holds, else the first scene in replay order.
fn current_scene_id(s: &AppState) -> Option<String> {
    let scenes = crate::scenes::scenes(&s.store.document);
    if scenes.is_empty() {
        return None;
    }
    if let Some(id) = s
        .selected
        .iter()
        .find(|id| scenes.iter().any(|sc| &sc.id == *id))
    {
        return Some(id.clone());
    }
    if let Some(id) = &s.presentation_preview
        && scenes.iter().any(|sc| &sc.id == id)
    {
        return Some(id.clone());
    }
    scenes.into_iter().next().map(|sc| sc.id)
}

pub(super) fn execute_ui(s: &mut AppState, ui: UiAction, tx: &mut Tx) {
    match ui {
        UiAction::New => s.new_document(),
        UiAction::ToggleImages => s.toggle_images(),
        UiAction::NextImage | UiAction::PreviousImage => {
            let count = s.image_count();
            if count > 1 {
                let step = if ui == UiAction::NextImage {
                    1
                } else {
                    count - 1
                };
                s.switch_image((s.active_image() + step) % count);
            }
        }
        UiAction::SwitchImage(index) => {
            if index < s.image_count() && index != s.active_image() {
                s.switch_image(index);
            }
        }
        UiAction::CloseImage => s.close_image(s.active_image()),
        UiAction::Open => s.open_file(tx),
        UiAction::OpenProjects => s.open_projects_dialog(tx),
        UiAction::RevealInFileManager => s.reveal_current_drawing(),
        UiAction::OpenExternal => s.open_external_dialog(tx),
        UiAction::Share => s.start_share(tx),
        UiAction::MergeDrawing => s.merge_drawing(tx, false),
        UiAction::ImportDocument => s.open_doc_import_picker(tx),
        UiAction::CompareDrawing => s.merge_drawing(tx, true),
        UiAction::LiveConnections => s.open_live_connections(),
        UiAction::StopAllLiveLinks => s.share_links_run(crate::app::share_links::LinkOp::StopAll),
        UiAction::CopyAsMermaid => crate::diagram::print::copy_as_mermaid(s, tx),
        UiAction::CopyAsD2 => crate::diagram::print::copy_as_d2(s, tx),
        UiAction::DiagramBlockFromSelection => {
            crate::diagram::print::make_block_from_selection(s, crate::scene::DiagramLang::Mermaid);
        }
        UiAction::Save => s.save_drawing(),
        UiAction::SaveAs => s.save_as(tx),
        UiAction::Export => s.open_export(crate::app::ExportFormat::Png),
        UiAction::Replay => s.open_replay(),
        UiAction::Present => s.start_presenting(tx),
        UiAction::PresentFromSelection => s.start_presenting_from_selection(tx),
        UiAction::AskAi => s.show_prompt(),
        UiAction::Settings => s.open_settings(),
        UiAction::SettingsAppearance => {
            s.open_settings();
            // Settings shows one category at a time; this action selects Appearance.
            s.settings_section = 0;
        }
        UiAction::PresentationSettings => s.open_presentation_settings(),
        UiAction::ExportCurrentScene => {
            let scene = current_scene_id(s);
            s.open_export(crate::canvas_api::ExportFormat::Png);
            if let Some(id) = scene {
                s.set_export_scope(ExportScope::Scene(id));
            }
        }
        UiAction::Help => s.open_help(),
        UiAction::WhatsNew => s.open_whats_new(),
        UiAction::TutorialLibrary => s.open_tutorial_library(),
        UiAction::GuidedTour => s.start_tour(),
        UiAction::History => s.open_history(),
        UiAction::CommandPalette => s.open_command_palette(),
        UiAction::Templates => s.open_templates_mode(),
        UiAction::Find => s.open_find_mode(),
        UiAction::NewTemplate => s.run_template_command(super::template_ui::TemplateCommand::New),
        UiAction::NewDrawingFromTemplate => {
            s.run_template_command(super::template_ui::TemplateCommand::NewDrawing)
        }
        UiAction::EditTemplateBoard => {
            s.run_template_command(super::template_ui::TemplateCommand::Edit)
        }
        UiAction::DuplicateTemplate => {
            s.run_template_command(super::template_ui::TemplateCommand::Duplicate)
        }
        UiAction::DeleteTemplate => {
            s.run_template_command(super::template_ui::TemplateCommand::Delete)
        }
        UiAction::NewStyle => s.run_style_command(super::style_ui::StyleCommand::New),
        UiAction::OpenStyles => s.run_style_command(super::style_ui::StyleCommand::Open),
        UiAction::SetDefaultStyle => s.run_style_command(super::style_ui::StyleCommand::SetDefault),
        UiAction::DuplicateStyle => s.run_style_command(super::style_ui::StyleCommand::Duplicate),
        UiAction::EditStyleBoard => s.run_style_command(super::style_ui::StyleCommand::Edit),
        UiAction::DeleteStyle => s.run_style_command(super::style_ui::StyleCommand::Delete),
        UiAction::Shapes => {
            if s.modal == Modal::None {
                s.open_shapes_panel();
            }
        }
        UiAction::Stamps => s.open_stamps(),
        UiAction::ToggleLayers => s.layers_panel = !s.layers_panel,
        UiAction::ToggleScenes => s.toggle_scenes_layer(),
        UiAction::ClearRegion => s.clear_region(),
        UiAction::ShowQuickStart => s.show_quick_start(),
        UiAction::StopAiJobs => s.stop_newest_job(),
        UiAction::CancelGesture => {
            if s.gesture.is_some() {
                s.cancel_gesture();
            }
        }
    }
}

/// Scores an action for a query, or None when some query word matches nothing. Empty query
/// scores 0 for everything, keeping registry order. Title substring beats keyword substring,
/// which beats a scattered subsequence; every word must match somewhere.
pub fn score(query: &str, action: &Action) -> Option<i32> {
    let query = query.trim().to_lowercase();
    let title = action.title.to_lowercase();
    let category = action.category.to_lowercase();
    let keywords = action.keywords.to_lowercase();
    let id_words = action.id.replace(['.', ':', '/'], " ");
    crate::packs::score_text(
        &query,
        &[
            (&title, 100),
            (&keywords, 40),
            (&category, 20),
            (&id_words, 10),
        ],
    )
}

/// The actions matching a query, best first, keeping registry order for ties.
pub fn search(actions: &[Action], query: &str) -> Vec<(Action, i32)> {
    let mut scored: Vec<(usize, Action, i32)> = actions
        .iter()
        .enumerate()
        .filter_map(|(index, action)| {
            score(query, action).map(|points| (index, action.clone(), points))
        })
        .collect();
    scored.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    scored
        .into_iter()
        .map(|(_, action, points)| (action, points))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(actions: &[Action], query: &str) -> Vec<String> {
        search(actions, query)
            .into_iter()
            .map(|(a, _)| a.title)
            .collect()
    }

    #[test]
    fn the_table_covers_every_command_family_with_unique_ids() {
        let actions = builtin_actions();
        let ids: Vec<&str> = actions.iter().map(|a| a.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(ids.len(), sorted.len(), "action ids are unique");
        for expected in [
            "edit.undo",
            "edit.redo",
            "edit.delete",
            "edit.copy",
            "edit.paste",
            "edit.duplicate",
            "arrange.align-left",
            "arrange.lock",
            "view.fit",
            "view.zoom-in",
            "tool.pen",
            "insert.rectangle",
            "insert.erd",
            "insert.database",
            "file.save",
            "file.export",
            "view.present",
            "ai.ask",
            "canvas.find",
            "canvas.templates",
        ] {
            assert!(ids.contains(&expected), "missing {expected}");
        }
        assert!(
            actions.len() >= 80,
            "the palette covers the whole app, got {}",
            actions.len()
        );
    }

    #[test]
    fn search_ranks_substrings_first_and_needs_every_word() {
        let actions = builtin_actions();
        let undo_first = titles(&actions, "undo");
        assert_eq!(undo_first.first().map(String::as_str), Some("Undo"));
        let fit = titles(&actions, "fit selection");
        assert_eq!(
            fit.first().map(String::as_str),
            Some("Fit selection in window")
        );
        assert!(
            titles(&actions, "undo zzznope").is_empty(),
            "every word must match"
        );
        assert_eq!(
            search(&actions, "").len(),
            actions.len(),
            "empty query keeps the registry"
        );
        assert!(
            titles(&actions, "slct al")
                .iter()
                .any(|t| t == "Select all"),
            "subsequence still finds"
        );
    }

    #[test]
    fn registering_replaces_by_id() {
        let mut list = builtin_actions();
        let before = list.len();
        register_action(
            &mut list,
            Action::new(
                "edit.undo",
                "Undo (later)",
                "Edit",
                "",
                None,
                ActionKind::Command(Command::Undo),
            ),
        );
        assert_eq!(list.len(), before, "same id replaces, not duplicates");
        assert_eq!(
            list.iter().find(|a| a.id == "edit.undo").unwrap().title,
            "Undo (later)"
        );
    }

    #[test]
    fn availability_explains_itself() {
        let mut s = crate::app::tests::state();
        let actions = builtin_actions();
        let find = |id: &str| actions.iter().find(|a| a.id == id).unwrap().clone();
        let reason = |id: &str| availability(&s, &find(id)).unwrap_err();
        assert!(
            reason("edit.undo").contains("Nothing to undo"),
            "{}",
            reason("edit.undo")
        );
        assert!(reason("edit.delete").contains("Nothing selected"));
        assert!(reason("arrange.align-left").contains("at least two"));
        assert!(reason("view.present").contains("Nothing to present"));
        assert!(reason("canvas.find").contains("empty"));
        s.store
            .document
            .elements
            .push(crate::scene::Element::new("rect", 0.0, 0.0));
        let mut next = s.store.document.clone();
        next.elements[0].label = Some("Box".into());
        assert!(s.commit(next));
        assert!(availability(&s, &find("edit.undo")).is_ok());
        assert!(availability(&s, &find("edit.select-all")).is_ok());
        assert!(availability(&s, &find("view.present")).is_ok());
    }

    #[test]
    fn extension_hook_and_dynamic_actions_join_the_list() {
        let mut s = crate::app::tests::state();
        s.user_templates = vec![super::super::templates::UserTemplate {
            slug: "mine".into(),
            name: "Mine".into(),
            elements: 2,
        }];
        let all = all_actions(&s);
        assert!(all.iter().any(|a| a.id == "template.mine"));
        assert!(all.iter().any(|a| a.category == "Templates"));
    }

    #[test]
    fn automation_entries_match_the_ui_visibility_flag() {
        // Scripts stay an agent surface while SHOW_AUTOMATION_UI is false; the
        // internal commands stay intact either way, but no editor entry (palette,
        // shortcut, chrome, Settings, help) exposes them.
        let actions = builtin_actions();
        let ids: Vec<&str> = actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids.contains(&"automation.panel"),
            crate::app::automation::SHOW_AUTOMATION_UI,
            "palette Automation panel entry follows the flag"
        );
        assert_eq!(
            ids.contains(&"automation.recipes"),
            crate::app::automation::SHOW_AUTOMATION_UI,
            "palette Automation recipes entry follows the flag"
        );
    }
}

#[cfg(test)]
mod cf2_flow_tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::{Element, Flow, FlowLook};

    #[test]
    fn flow_actions_are_in_the_command_palette() {
        let actions = builtin_actions();
        let flow = actions
            .iter()
            .find(|a| a.id == "drawing.animate-flow")
            .expect("toggle animation action");
        assert_eq!(flow.title, "Toggle flow & effect animation");
        assert_eq!(flow.kind, ActionKind::Command(Command::ToggleAnimateFlow));
        let add = actions
            .iter()
            .find(|a| a.id == "edit.add-flow")
            .expect("add flow action");
        assert_eq!(add.title, "Add flow to selected connectors");
        assert_eq!(add.kind, ActionKind::Command(Command::AddConnectorFlow));
        let glow = actions
            .iter()
            .find(|a| a.id == "edit.add-effect-glow")
            .expect("add glow effect action");
        assert_eq!(glow.title, "Add glow effect to selection");
        assert_eq!(glow.kind, ActionKind::Command(Command::AddGlowEffect));
        let trace = actions
            .iter()
            .find(|a| a.id == "edit.add-effect-trace")
            .expect("add trace effect action");
        assert_eq!(trace.title, "Add self-draw trace to selection");
        assert_eq!(trace.kind, ActionKind::Command(Command::AddTraceEffect));
        let clear = actions
            .iter()
            .find(|a| a.id == "edit.clear-effects")
            .expect("clear effects action");
        assert_eq!(clear.title, "Clear effects from selection");
        assert_eq!(clear.kind, ActionKind::Command(Command::ClearEffects));
    }

    #[test]
    fn add_flow_to_selected_connectors_is_one_undo_step_and_keeps_existing_flow() {
        let mut s = state();
        let mut a = Element::new("arrow", 20.0, 20.0);
        a.id = "a".into();
        a.points = vec![[0.0, 0.0], [100.0, 0.0]];
        a.w = 100.0;
        let mut b = Element::new("arrow", 20.0, 80.0);
        b.id = "b".into();
        b.points = vec![[0.0, 0.0], [100.0, 0.0]];
        b.w = 100.0;
        b.style.flow = Some(Flow {
            look: FlowLook::Pulse,
            ..Default::default()
        });
        s.store.document.elements = vec![a, b];
        s.selected = vec!["a".into(), "b".into()];
        let revision = s.store.revision;
        assert!(s.can(&Command::AddConnectorFlow));
        s.run(Command::AddConnectorFlow, &mut Tx::default());
        assert_eq!(s.store.revision, revision + 1);
        assert_eq!(
            s.store.document.elements[0]
                .style
                .flow
                .as_ref()
                .map(|f| f.look),
            Some(FlowLook::Dots)
        );
        assert_eq!(
            s.store.document.elements[1]
                .style
                .flow
                .as_ref()
                .map(|f| f.look),
            Some(FlowLook::Pulse),
            "an existing flow is left as it was"
        );
        let after = s.store.revision;
        s.run(Command::AddConnectorFlow, &mut Tx::default());
        assert_eq!(
            s.store.revision, after,
            "nothing left to add is no undo step"
        );
        s.selected.clear();
        assert!(!s.can(&Command::AddConnectorFlow));
    }

    #[test]
    fn toggle_animate_flow_command_flips_the_setting() {
        let mut s = state();
        let starting = s.settings.animate_flow;
        s.run(Command::ToggleAnimateFlow, &mut Tx::default());
        assert_eq!(s.settings.animate_flow, !starting);
        s.run(Command::ToggleAnimateFlow, &mut Tx::default());
        assert_eq!(s.settings.animate_flow, starting);
    }
}

#[cfg(test)]
mod diagram_out_tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::{Bindings, Element};
    use rune::{Key, KeyEvent, Mods, TextEdit};

    fn shape(id: &str, kind: &str, x: f32, y: f32, label: &str) -> Element {
        let mut e = Element::new(kind, x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 120.0, 70.0);
        e.label = Some(label.into());
        e
    }

    fn action(id: &str) -> Action {
        let s = state();
        all_actions(&s)
            .into_iter()
            .find(|a| a.id == id)
            .unwrap_or_else(|| panic!("missing action {id}"))
    }

    #[test]
    fn diagram_text_out_actions_are_listed_with_reasons() {
        let mut s = state();
        for (id, title) in [
            ("diagram.copy-mermaid", "Copy as Mermaid"),
            ("diagram.copy-d2", "Copy as D2"),
            ("diagram.make-block", "Make diagram block from selection"),
        ] {
            let a = all_actions(&s).into_iter().find(|a| a.id == id).unwrap();
            assert_eq!(a.title, title);
            assert!(
                availability(&s, &a).is_err(),
                "{id} available with nothing selected"
            );
        }
        let mut a = shape("a", "rect", 100.0, 100.0, "Alpha");
        a.locked = true;
        s.store.document.elements.push(a);
        s.selected = vec!["a".into()];
        let copy = action("diagram.copy-mermaid");
        let reason = availability(&s, &copy).unwrap_err();
        assert!(reason.contains("Unlock"), "{reason}");
        s.store.document.elements[0].locked = false;
        assert!(availability(&s, &copy).is_ok());
        let make = action("diagram.make-block");
        assert!(availability(&s, &make).is_ok());
        // An unlabelled shape cannot become a diagram node.
        let mut bare = shape("b", "rect", 300.0, 100.0, "");
        bare.label = None;
        s.store.document.elements.push(bare);
        s.selected = vec!["b".into()];
        assert!(availability(&s, &make).is_err());
    }

    #[test]
    fn make_diagram_block_command_is_one_undo_step_and_selects_the_block() {
        let mut s = state();
        let a = shape("a", "rect", 100.0, 100.0, "Alpha");
        let b = shape("b", "diamond", 400.0, 300.0, "Beta");
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "e1".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        s.store.document.elements.extend([a, b, arrow]);
        s.selected = vec!["a".into(), "b".into(), "e1".into()];
        let make = all_actions(&s)
            .into_iter()
            .find(|a| a.id == "diagram.make-block")
            .unwrap();
        let before = s.store.revision;
        let mut tx = Tx::default();
        execute(&mut s, &make, &mut tx);
        assert_eq!(s.store.revision, before + 1, "one undo step");
        assert_eq!(s.store.document.elements.len(), 1);
        let block = &s.store.document.elements[0];
        assert_eq!(block.kind, "diagram");
        assert_eq!(s.selected, vec![block.id.clone()]);
        let data = block.diagram.as_ref().unwrap();
        assert!(
            data.text.contains("Alpha") && data.text.contains("Beta"),
            "{}",
            data.text
        );
        assert_eq!(data.placed.len(), 2);
        assert!(s.store.undo());
        assert_eq!(s.store.document.elements.len(), 3);
        assert_eq!(s.store.document.elements[0].id, "a");
    }

    #[test]
    fn copy_as_commands_write_mermaid_and_d2_to_the_clipboard_through_the_palette() {
        for (id, query, needle) in [
            ("diagram.copy-mermaid", "copy as mermaid", "flowchart"),
            ("diagram.copy-d2", "copy as d2", "direction:"),
        ] {
            let clipboard = rune::clipboard::memory();
            let mut s = state();
            let a = shape("a", "rect", 100.0, 100.0, "Alpha");
            let b = shape("b", "rect", 400.0, 100.0, "Beta");
            let mut arrow = Element::new("arrow", 0.0, 0.0);
            arrow.id = "e1".into();
            arrow.bindings = Some(Bindings {
                start_id: Some("a".into()),
                end_id: Some("b".into()),
                ..Bindings::default()
            });
            s.store.document.elements.extend([a, b, arrow]);
            s.selected = vec!["a".into(), "b".into(), "e1".into()];
            let revision = s.store.revision;
            let mut rt = crate::app::tests::rt_for(s);
            rt.use_clipboard(&clipboard);
            rt.key(KeyEvent {
                key: Key::Command('p'),
                mods: Mods {
                    shift: true,
                    cmd: true,
                    ..Mods::default()
                },
            });
            rt.frame(0.01);
            assert_eq!(rt.state.modal, Modal::CommandPalette);
            rt.state.command_palette.query = TextEdit::new(query);
            rt.state.command_palette.selected = 0;
            let rows = rt.state.palette_rows();
            assert_eq!(
                rows.first().map(|r| r.action.id.as_str()),
                Some(id),
                "query {query} should find {id}: {:?}",
                rows.iter().map(|r| &r.action.id).collect::<Vec<_>>()
            );
            rt.key(KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            });
            rt.frame(0.02);
            let copied = clipboard.text().expect("copy wrote text");
            let copied = copied.as_str();
            assert!(copied.contains(needle), "{id}: {copied}");
            assert!(
                copied.contains("Alpha") && copied.contains("Beta"),
                "{id}: {copied}"
            );
            assert_eq!(rt.state.store.revision, revision, "{id} is read-only");
        }
    }
}

#[cfg(test)]
mod hotkey_label_tests {
    use super::*;

    fn shortcut_of(actions: &[Action], id: &str) -> Option<String> {
        actions
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.shortcut.clone())
    }

    #[test]
    fn shapes_scenes_and_lane_shortcut_labels_match_the_key_map() {
        let mut actions = builtin_actions();
        actions.extend(extension_actions());
        assert_eq!(
            shortcut_of(&actions, "insert.shapes").as_deref(),
            Some("Shift+S")
        );
        assert_eq!(
            shortcut_of(&actions, "view.scenes").as_deref(),
            Some("Shift+X")
        );
        assert_eq!(
            shortcut_of(&actions, "arrange.insert-lane-before").as_deref(),
            Some("Alt+Shift+Enter")
        );
        assert_eq!(
            shortcut_of(&actions, "arrange.insert-lane-after").as_deref(),
            Some("Alt+Enter")
        );
    }

    #[test]
    fn no_insert_pair_shares_a_single_key_shortcut() {
        let mut actions = builtin_actions();
        actions.extend(extension_actions());
        let mut seen: Vec<(&str, &str)> = Vec::new();
        for action in actions.iter().filter(|a| a.id.starts_with("insert.")) {
            let Some(key) = action.shortcut.as_deref().filter(|s| !s.contains('+')) else {
                continue;
            };
            if let Some((other, _)) = seen.iter().find(|(_, k)| *k == key) {
                panic!("{} and {} both use the shortcut {}", other, action.id, key);
            }
            seen.push((action.id.as_str(), key));
        }
    }
}
