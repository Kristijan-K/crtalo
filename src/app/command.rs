//! Tools, commands and per-document drawing defaults: the one place every keystroke, toolbar
//! press and shortcut goes through, so the chrome agent's UI only needs to call `AppState::run`
//! and `AppState::can`.
use super::{AppState, Modal};
use crate::boolean_ops::BooleanOp;
use crate::scene::{
    Align, Arrowhead, Brush, DEFAULT_CLEARANCE, DEFAULT_ELBOW_CORNER_RADIUS, DEFAULT_GRID_STEP,
    DEFAULT_LINE_SPACING, Dash, Effect, EffectKind, Element, FillStyle, Flow, Font, Hand,
    LineJump, Route, Style,
};

/// The active tool: what a canvas gesture does. Replaces the old three-way `Mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Hand,
    Pen,
    Highlighter,
    Eraser,
    Rect,
    Ellipse,
    Diamond,
    Triangle,
    Line,
    Arrow,
    Text,
    Sticky,
    Frame,
    Pin,
    /// Drag from a spot to a note: an arrow bound to what it starts on, ending in a note box or on another element.
    Callout,
    Code,
    #[allow(dead_code)]
    Ui,
    Laser,
    Eyedropper,
    /// Drag a rectangle to mark part of the canvas for Tidy or AI. See region.rs.
    Region,
    /// Drag a rectangle to make a scene for the replay camera. Shows the Scenes layer. See scene_edit.rs.
    Scene,
}

impl Tool {
    /// The element kind a drag or click with this tool inserts, for the tools that insert a
    /// plain box element. Pen-like and connector tools build their element from the gesture
    /// itself instead.
    pub fn shape_kind(self) -> Option<&'static str> {
        match self {
            Tool::Rect => Some("rect"),
            Tool::Ellipse => Some("ellipse"),
            Tool::Diamond => Some("diamond"),
            Tool::Triangle => Some("triangle"),
            Tool::Sticky => Some("sticky"),
            Tool::Frame => Some("frame"),
            Tool::Code => Some("code"),
            _ => None,
        }
    }

    pub fn is_pen(self) -> bool {
        matches!(self, Tool::Pen | Tool::Highlighter)
    }

    pub fn is_connector(self) -> bool {
        matches!(self, Tool::Line | Tool::Arrow)
    }
}

/// The colour the highlighter draws in when its remembered colour is `auto`. It is the yellow of
/// the highlighter icon, so a highlighter is never mistaken for theme ink.
pub const HIGHLIGHT_COLOUR: &str = "#f2c94c";

/// The style and stroke settings a new element is drawn with. The chrome agent's style panel
/// changes these; everything that creates an element reads them.
///
/// The width and hand are remembered per family of tool, so a thick pen does not make thick
/// boxes and arrows: the pen's values are the top-level `width` and `hand`; the highlighter,
/// shapes and connectors have their own (`highlight`, `shape`, `connector`). The stroke colour
/// is shared by the pen, shapes and connectors, while the highlighter keeps its own colour in
/// `highlight.stroke`. Use `width_for`, `hand_for` and `stroke_for` to read the family of a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Defaults {
    pub stroke: String,
    pub fill: String,
    pub brush: Brush,
    pub hand: Hand,
    pub width: f32,
    pub opacity: f32,
    pub fill_style: FillStyle,
    pub font: Font,
    pub font_size: f32,
    pub align: Align,
    pub dash: Dash,
    pub route: Route,
    /// Elbow corner radius of a line or arrow.
    pub corner_radius: f32,
    /// Whether new lines and arrows use the smart-grid router (off, as legacy connectors are).
    pub smart_grid: bool,
    /// Smart-grid routing step in world units; zero follows the document grid.
    pub grid_step: f32,
    /// Distance between parallel smart-grid routes, in world units.
    pub line_spacing: f32,
    /// Minimum distance smart-grid routes keep from shapes and other routes, in world units.
    pub clearance: f32,
    /// Whether the smart router avoids crossings when another route is possible.
    pub avoid_crossings: bool,
    /// Flow particles new connectors start with; `None` means none.
    pub flow: Option<Flow>,
    /// Visual effect new non-scene elements start with; `None` means none.
    pub effect: Option<Effect>,
    /// How a crossing is drawn where two routed lines meet.
    pub line_jump: LineJump,
    pub arrow_start: Option<Arrowhead>,
    pub arrow_end: Option<Arrowhead>,
    /// Separate arrowheads for plain `Tool::Line` so editing an arrow does not leak heads onto lines.
    pub line_arrow_start: Option<Arrowhead>,
    pub line_arrow_end: Option<Arrowhead>,
    /// The UML relationship chosen for the next connector, if any.
    pub relation: Option<crate::scene::Relation>,
    /// Rectangles, ellipses and diamonds.
    pub shape: ShapeDefaults,
    /// Lines and arrows.
    pub connector: ConnectorDefaults,
    /// The highlighter tool.
    pub highlight: HighlightDefaults,
}

/// The width and hand a box shape is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeDefaults {
    pub width: f32,
    pub hand: Hand,
}

/// The width a line or arrow is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectorDefaults {
    pub width: f32,
}

/// The colour and width of the highlighter. Its colour is separate from the pen's, so picking a
/// swatch for the pen does not repaint the highlighter, and the other way round.
#[derive(Clone, Debug, PartialEq)]
pub struct HighlightDefaults {
    pub stroke: String,
    pub width: f32,
}

fn is_preset_label(label: Option<&str>) -> bool {
    label.is_none_or(|text| {
        text.is_empty()
            || crate::scene::Relation::ALL
                .iter()
                .any(|relation| crate::uml::relation::preset_label(*relation) == Some(text))
    })
}

impl Default for Defaults {
    fn default() -> Self {
        let s = Style::default();
        Self {
            // Theme-adaptive ink, so a new stroke is readable on light and dark paper alike.
            stroke: "auto".into(),
            fill: s.fill,
            brush: Brush::Ink,
            // Hand-drawn pen strokes by default; Clean stays available in the hand picker.
            // Shapes have their own hand (`shape.hand`), which starts Clean.
            hand: Hand::Sketch,
            width: s.stroke_width,
            opacity: s.opacity,
            // Shapes start unfilled; picking a fill colour makes one visible immediately.
            fill_style: FillStyle::None,
            font: Font::default(),
            font_size: 14.0,
            align: Align::default(),
            dash: s.dash,
            route: s.route,
            corner_radius: DEFAULT_ELBOW_CORNER_RADIUS,
            // Legacy connectors are off by default; opting in is per connector or per default.
            smart_grid: s.smart_grid,
            grid_step: DEFAULT_GRID_STEP,
            line_spacing: DEFAULT_LINE_SPACING,
            clearance: DEFAULT_CLEARANCE,
            avoid_crossings: s.avoid_crossings,
            flow: None,
            effect: None,
            line_jump: s.line_jump,
            arrow_start: s.arrow_start,
            arrow_end: s.arrow_end,
            line_arrow_start: None,
            line_arrow_end: None,
            relation: None,
            // Boxes and connectors start a little thinner than the pen, which is for writing, and
            // boxes start Clean: a shape is exact geometry unless a hand is picked for it.
            shape: ShapeDefaults {
                width: 1.5,
                hand: Hand::Clean,
            },
            connector: ConnectorDefaults { width: 1.5 },
            highlight: HighlightDefaults {
                stroke: HIGHLIGHT_COLOUR.into(),
                width: 18.0,
            },
        }
    }
}

impl Defaults {
    pub fn apply_saved(&mut self, saved: &crate::ai::SavedArrowDefaults) {
        self.route = saved.route;
        self.smart_grid = saved.smart_grid;
        self.corner_radius = saved.corner_radius;
        self.dash = saved.dash;
        self.line_jump = saved.line_jump;
        self.avoid_crossings = saved.avoid_crossings;
        self.grid_step = saved.grid_step;
        self.line_spacing = saved.line_spacing;
        self.clearance = saved.clearance;
        if saved.stroke_width.is_finite() && saved.stroke_width > 0.0 {
            self.connector.width = saved.stroke_width;
        }
        self.arrow_start = saved.arrow_start;
        self.arrow_end = saved.arrow_end;
        self.relation = saved.relation;
        self.line_arrow_start = saved.line_arrow_start;
        self.line_arrow_end = saved.line_arrow_end;
    }

    pub fn to_saved(&self) -> crate::ai::SavedArrowDefaults {
        crate::ai::SavedArrowDefaults {
            route: self.route,
            smart_grid: self.smart_grid,
            corner_radius: self.corner_radius,
            dash: self.dash,
            line_jump: self.line_jump,
            avoid_crossings: self.avoid_crossings,
            grid_step: self.grid_step,
            line_spacing: self.line_spacing,
            clearance: self.clearance,
            stroke_width: self.connector.width,
            arrow_start: self.arrow_start,
            arrow_end: self.arrow_end,
            relation: self.relation,
            line_arrow_start: self.line_arrow_start,
            line_arrow_end: self.line_arrow_end,
        }
    }

    /// A new element at `x, y` (its centre, as `Element::new` takes it). The current stroke
    /// colour and opacity and fill style are applied wherever the kind draws with them: boxes take
    /// the fill, their own width and hand, while lines and arrows take the connector width, and
    /// freehand strokes take the pen's width and hand. Lines, arrows, text and freehand strokes
    /// take the stroke colour. Each kind keeps its own structural look (a sticky note's colour, a
    /// table's rule).
    pub fn element(&self, kind: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new(kind, x, y);
        let is_box = matches!(kind, "rect" | "ellipse" | "diamond" | "triangle");
        if is_box {
            e.style.fill = self.fill.clone();
            e.hand = (self.shape.hand != Hand::Clean).then_some(self.shape.hand);
        }
        if matches!(
            kind,
            "rect" | "ellipse" | "diamond" | "triangle" | "line" | "arrow" | "text" | "freehand"
        ) {
            e.style.stroke = self.stroke.clone();
        }
        e.style.stroke_width = match kind {
            "rect" | "ellipse" | "diamond" | "triangle" => self.shape.width,
            "line" | "arrow" => self.connector.width,
            _ => self.width,
        };
        e.style.opacity = self.opacity;
        if matches!(kind, "rect" | "ellipse" | "diamond" | "triangle" | "freehand") {
            e.style.fill_style = self.fill_style;
        }
        if matches!(kind, "line" | "arrow") {
            e.style.dash = self.dash;
            e.style.route = if self.smart_grid {
                Route::Elbow
            } else {
                self.route
            };
            e.style.corner_radius = self.corner_radius;
            e.style.smart_grid = self.smart_grid;
            e.style.grid_step = self.grid_step;
            e.style.line_spacing = self.line_spacing;
            e.style.clearance = self.clearance;
            e.style.avoid_crossings = self.avoid_crossings;
            e.style.line_jump = self.line_jump;
            e.style.flow = self.flow.clone();
            if kind == "line" {
                e.style.arrow_start = self.line_arrow_start;
                e.style.arrow_end = self.line_arrow_end;
            } else {
                e.style.arrow_start = self.arrow_start;
                e.style.arrow_end = self.arrow_end;
            }
            if self.relation.is_some() {
                e.connector = Some(crate::scene::ConnectorExtras {
                    relation: self.relation,
                    start_label: None,
                    end_label: None,
                });
                if let Some(label) = self
                    .relation
                    .filter(|_| is_preset_label(e.label.as_deref()))
                    .and_then(crate::uml::relation::preset_label)
                {
                    e.label = Some(label.to_owned());
                }
            }
        }
        if kind == "text" {
            e.style.font = Some(self.font);
            e.style.font_size = Some(self.font_size);
            e.style.align = Some(self.align);
            crate::render::text::fit_text_box(&mut e);
        }
        if kind == "freehand" {
            e.brush = Some(self.brush);
            e.hand = (self.hand != Hand::Clean).then_some(self.hand);
        }
        e
    }

    /// The width `tool` draws with: the highlighter's, a box's, a connector's, or the pen's for
    /// every other tool.
    pub fn width_for(&self, tool: Tool) -> f32 {
        match tool {
            Tool::Highlighter => self.highlight.width,
            Tool::Rect | Tool::Ellipse | Tool::Diamond | Tool::Triangle => self.shape.width,
            Tool::Line | Tool::Arrow => self.connector.width,
            _ => self.width,
        }
    }

    /// Remembers `width` for `tool`'s family. See `width_for`.
    pub fn set_width_for(&mut self, tool: Tool, width: f32) {
        match tool {
            Tool::Highlighter => self.highlight.width = width,
            Tool::Rect | Tool::Ellipse | Tool::Diamond | Tool::Triangle => self.shape.width = width,
            Tool::Line | Tool::Arrow => self.connector.width = width,
            _ => self.width = width,
        }
    }

    /// The hand `tool` draws with. Only boxes have their own; the rest use the pen's.
    pub fn hand_for(&self, tool: Tool) -> Hand {
        match tool {
            Tool::Rect | Tool::Ellipse | Tool::Diamond | Tool::Triangle => self.shape.hand,
            _ => self.hand,
        }
    }

    /// Remembers `hand` for `tool`'s family. See `hand_for`.
    pub fn set_hand_for(&mut self, tool: Tool, hand: Hand) {
        match tool {
            Tool::Rect | Tool::Ellipse | Tool::Diamond | Tool::Triangle => self.shape.hand = hand,
            _ => self.hand = hand,
        }
    }

    /// The stroke colour `tool` draws with: the highlighter's own colour, or the shared one.
    pub fn stroke_for(&self, tool: Tool) -> &str {
        match tool {
            Tool::Highlighter => &self.highlight.stroke,
            _ => &self.stroke,
        }
    }

    /// The colour and width a freehand stroke is drawn with: the pen's, or the highlighter's own
    /// when `highlighter`, where `auto` is its default yellow. The live preview and the committed
    /// stroke both read this, so the stroke does not change on release.
    pub fn freehand_look(&self, highlighter: bool) -> (String, f32) {
        if highlighter {
            let colour = match self.highlight.stroke.as_str() {
                "auto" => HIGHLIGHT_COLOUR.to_owned(),
                colour => colour.to_owned(),
            };
            (colour, self.highlight.width)
        } else {
            (self.stroke.clone(), self.width)
        }
    }

    /// The colour and width a line or arrow is drawn with: the shared stroke colour and the
    /// connector's width. The live preview and the committed connector both read this.
    pub fn connector_look(&self) -> (String, f32) {
        (self.stroke.clone(), self.connector.width)
    }

    /// Remembers `colour` for `tool`: the highlighter keeps its own, every other tool shares the
    /// stroke colour. Picking `auto` with the highlighter means its default yellow.
    pub fn set_stroke_for(&mut self, tool: Tool, colour: &str) {
        match tool {
            Tool::Highlighter if colour == "auto" => {
                self.highlight.stroke = HIGHLIGHT_COLOUR.into();
            }
            Tool::Highlighter => self.highlight.stroke = colour.to_owned(),
            _ => self.stroke = colour.to_owned(),
        }
    }
}

/// Which edge or pair of edges an alignment command moves selected elements to. Most of these
/// are constructed only by the chrome agent's align buttons.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align2 {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

/// Every user action that changes the document, the selection or the tool. Keyboard shortcuts
/// and the chrome agent's toolbar, style panel and layers list both call `AppState::run` with
/// one of these instead of reaching into `AppState` directly.
#[allow(dead_code)]
// Most of these are constructed by the chrome agent's toolbar, style
// panel and layers list, which this tree does not build.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    SelectTool(Tool),
    /// Save the selection as a stamp, after asking for its name.
    SaveStamp,
    /// Make a reusable component master from the selection, replacing it in
    /// place with a linked instance. See app/components.rs.
    CreateComponent,
    /// Place a linked instance of the newest component master at the pointer.
    InsertComponent,
    /// Update the selected instances from their masters.
    UpdateComponents,
    /// Update every instance in the drawing from its master.
    UpdateAllComponents,
    /// Write the selected instance back into its master, updating all its instances.
    AdoptComponent,
    /// Reset the selected instances to their masters (defaults, no overrides).
    ResetComponent,
    /// Detach the selected instances, keeping their elements as ordinary shapes.
    DetachComponent,
    /// Show or hide the Components library panel (masters, tokens, styles).
    ComponentLibrary,
    /// Number the pins in the series of the selected pins or pictures, or in every series when neither is selected.
    RenumberPins,
    /// Restore the opacity and lock a traced picture had before it was traced.
    StopTracing,
    /// Switch the selected icon between the faithful Picture look and the hand-drawn Ink look.
    ChangeIconLook,
    /// Open the Shapes panel in replace mode to swap the selected shape for another stencil.
    ChangeShape,
    /// Edit the note of the selected pin, adding one beside it when it has none.
    EditPinNote,
    /// Make a chart linked to the selected table, beside it.
    ChartThis,
    /// Insert a swimlane directly before or after the selected lane in its stack.
    InsertLane {
        after: bool,
    },
    /// Move the selected lane one place earlier (up or left) or later (down or right) in its stack.
    MoveLane {
        later: bool,
    },
    /// Insert a default-size element of this tool's shape kind at the pointer.
    Insert,
    OpenText,
    /// Choose a picture file with the desktop portal and place it at the pointer.
    ImportImage,
    /// Open the selected timeline's, ERD table's or Markdown card's source, as a double-click does.
    EditSource,
    Undo,
    Redo,
    Delete,
    SelectAll,
    Deselect,
    CycleSelection {
        backward: bool,
    },
    Group,
    Ungroup,
    /// Combine the selected closed shapes (union, intersect, subtract or xor). See
    /// `crate::boolean_ops` for the geometry and `boolean.rs` for the selection rules.
    Boolean(BooleanOp),
    Lock,
    Unlock,
    /// Open the link editor modal for the selected element (web URL or local file).
    EditLink,
    /// Open the selected element's link in the default browser or file editor.
    OpenLink,
    /// Remove explicit links from the selected unlocked elements.
    RemoveLink,
    Hide,
    Show,
    BringToFront,
    SendToBack,
    BringForward,
    SendBackward,
    Align(Align2),
    DistributeHorizontal,
    DistributeVertical,
    MatchWidth,
    MatchHeight,
    MatchSize,
    FlipHorizontal,
    FlipVertical,
    Nudge {
        dx: f32,
        dy: f32,
    },
    Copy,
    Cut,
    Paste,
    PasteInPlace,
    /// Edit → Paste as…: choose one of the readings the clipboard has.
    PasteAs,
    Duplicate,
    CopyStyle,
    PasteStyle,
    Fit {
        selection: bool,
    },
    ZoomTo(f32),
    ZoomBy(f32),
    /// Show or hide the bottom-right minimap.
    ToggleMinimap,
    /// Show or hide the quality inspector panel, scanning when it opens stale.
    ToggleInspect,
    /// Preview and focus the next quality finding in the inspector's filter.
    InspectNext,
    /// Preview and focus the previous quality finding in the inspector's filter.
    InspectPrev,
    /// Turn smart neighbour snapping on or off. The choice is persisted.
    ToggleSmartSnap,
    /// Turn hold-to-shape on or off. The choice is persisted.
    ToggleHoldToShape,
    /// Turn stylus pressure & tilt recording on or off. The choice is persisted.
    TogglePenPressure,
    /// Turn recorded freehand stroke smoothing on or off. The choice is persisted.
    ToggleStrokeSmoothing,
    /// Turn the persisted "Animate flows & effects" setting on or off.
    ToggleAnimateFlow,
    /// Give every selected connector without a flow the default flow.
    AddConnectorFlow,
    /// Attach a glow effect to every selected non-scene element.
    AddGlowEffect,
    /// Attach a self-draw trace effect to every selected non-scene element.
    AddTraceEffect,
    /// Remove effects from every selected element.
    ClearEffects,
    /// Toggle the auto-layout panel (opening previews the layout on the canvas).
    /// Alt+Shift+L. See layoutui.rs.
    ToggleAutoLayout,
    /// Reroute bound connectors around boxes without moving any box. Alt+Shift+R.
    RerouteConnectors,
    /// Release the selected smart elbow connector's pinned segment so it can route freely again.
    UnpinSegment,
    /// Show or hide the Automation panel (scripts and recipes). See automation.rs.
    ToggleAutomation,
    /// Open the Automation panel on its Recipes page.
    OpenAutomationRecipes,
}

impl AppState {
    /// Whether `command` would currently do anything. The chrome agent uses this to grey out
    /// toolbar and menu entries; `run` is still safe to call when this is false, and does
    /// nothing.
    pub fn can(&self, command: &Command) -> bool {
        // The command palette is a modal that dispatches commands itself: 'can' answers for
        // the canvas behind it, and the palette closes before anything runs.
        let busy = (self.modal != Modal::None && self.modal != Modal::CommandPalette)
            || self.gesture_active();
        let unlocked = || self.selected_any(|e| !e.locked);
        match command {
            Command::SelectTool(_) | Command::Deselect => !busy,
            Command::Insert | Command::OpenText | Command::ImportImage => !busy,
            Command::EditSource => !busy && self.can_edit_source(),
            Command::RenumberPins => {
                !busy && super::annotate::renumber_applies(&self.store.document, &self.selected)
            }
            Command::StopTracing => !busy && self.selected_picture_traced(),
            Command::ChangeIconLook => !busy && self.can_change_icon_look(),
            Command::ChangeShape => !busy && self.can_change_shape(),
            Command::EditPinNote => {
                !busy
                    && super::annotate::selected_pin(&self.store.document, &self.selected)
                        .is_some_and(|e| !e.locked)
            }
            Command::InsertLane { .. } => !busy && self.single_lane_position().is_some(),
            Command::ChartThis => !busy && self.can_chart_this(),
            Command::MoveLane { later } => {
                !busy
                    && self.single_lane_position().is_some_and(|(index, count)| {
                        if *later { index + 1 < count } else { index > 0 }
                    })
            }
            Command::Undo => !busy && self.store.can_undo(),
            Command::Redo => !busy && self.store.can_redo(),
            Command::Delete => !busy && !self.selected.is_empty(),
            Command::Lock => !busy && unlocked(),
            Command::Unlock => !busy && self.selected_any(|e| e.locked),
            Command::EditLink => !busy && self.can_edit_link(),
            Command::OpenLink => !busy && self.can_open_link(),
            Command::RemoveLink => !busy && self.can_remove_link(),
            Command::Hide => !busy && self.selected_any(|e| !e.hidden && e.kind != "scene"),
            Command::Show => !busy && self.selected_any(|e| e.hidden && e.kind != "scene"),
            Command::BringToFront | Command::BringForward => !busy && self.can_reorder(true),
            Command::SendToBack | Command::SendBackward => !busy && self.can_reorder(false),
            Command::CopyStyle | Command::PasteStyle => {
                !busy && self.selected_any(|e| !e.locked && e.kind != "scene")
            }
            Command::SelectAll => !busy && !self.store.document.elements.is_empty(),
            Command::CycleSelection { .. } => !busy && !self.store.document.elements.is_empty(),
            Command::Group => !busy && self.can_group(),
            Command::Boolean(_) => !busy && self.can_boolean(),
            Command::SaveStamp => !busy && self.selected_any(|e| e.kind != "scene"),
            Command::CreateComponent => !busy && self.can_create_component(),
            Command::InsertComponent => !busy && !self.store.document.components.is_empty(),
            Command::UpdateComponents | Command::ResetComponent | Command::DetachComponent => {
                !busy && self.has_selected_instance()
            }
            Command::AdoptComponent => !busy && self.has_selected_instance(),
            Command::ComponentLibrary => !busy,
            Command::UpdateAllComponents => !busy && self.has_updatable_instance(),
            Command::Ungroup => !busy && self.selected_any(|e| e.group.is_some()),
            Command::Align(_) => !busy && self.unlocked_selected_count() >= 2,
            Command::FlipHorizontal => !busy && self.can_flip(true),
            Command::FlipVertical => !busy && self.can_flip(false),
            Command::DistributeHorizontal | Command::DistributeVertical => {
                !busy && self.unlocked_selected_count() >= 3
            }
            Command::MatchWidth => !busy && self.can_match_size(true, false),
            Command::MatchHeight => !busy && self.can_match_size(false, true),
            Command::MatchSize => !busy && self.can_match_size(true, true),
            Command::Nudge { .. } => !busy && unlocked(),
            Command::Copy | Command::Cut | Command::Duplicate => !busy && !self.selected.is_empty(),
            Command::Paste | Command::PasteInPlace | Command::PasteAs => !busy,
            Command::Fit { .. }
            | Command::ZoomTo(_)
            | Command::ZoomBy(_)
            | Command::ToggleMinimap
            | Command::ToggleSmartSnap
            | Command::ToggleHoldToShape
            | Command::TogglePenPressure
            | Command::ToggleStrokeSmoothing
            | Command::ToggleAnimateFlow => !busy,
            Command::AddConnectorFlow => {
                !busy
                    && self
                        .selected_any(|e| !e.locked && matches!(e.kind.as_str(), "line" | "arrow"))
            }
            Command::AddGlowEffect | Command::AddTraceEffect => {
                !busy && self.selected_any(|e| !e.locked && e.kind != "scene")
            }
            Command::ClearEffects => {
                !busy
                    && self
                        .selected_any(|e| !e.locked && e.kind != "scene" && e.style.effect.is_some())
            }
            Command::ToggleInspect => !busy,
            Command::InspectNext | Command::InspectPrev => {
                !busy && self.inspect.open && !self.inspect_filtered().is_empty()
            }
            Command::ToggleAutoLayout => {
                !busy && !self.presenting() && self.versions.preview.is_none()
            }
            Command::RerouteConnectors => self.can_reroute_connectors(),
            Command::UnpinSegment => !busy && self.can_unpin_segment(),
            Command::ToggleAutomation | Command::OpenAutomationRecipes => {
                !busy && !self.presenting()
            }
        }
    }

    /// Carry out `command` if `can` allows it. `tx` is only needed by commands that read the
    /// clipboard or wake the window.
    pub fn run(&mut self, command: Command, tx: &mut rune::Tx) {
        if !self.can(&command) {
            return;
        }
        match command {
            Command::SelectTool(tool) => self.set_tool(tool),
            Command::Insert => self.insert_with_tool(),
            Command::OpenText => self.open_text(),
            Command::ImportImage => self.choose_image(tx),
            Command::EditSource => {
                self.edit_selected_source();
            }
            Command::ChartThis => self.chart_this_table(),
            Command::Undo => self.undo(false),
            Command::Redo => self.undo(true),
            Command::Delete => self.delete_selected(),
            Command::SelectAll => self.select_all(),
            Command::Deselect => {
                self.selected.clear();
                self.tool = Tool::Select;
                self.pending_connector = None;
            }
            Command::CycleSelection { backward } => self.cycle_selection(backward),
            Command::Group => self.group_selected(),
            Command::Boolean(op) => {
                self.boolean_selected(op);
            }
            Command::SaveStamp => self.begin_save_stamp(),
            Command::CreateComponent => self.create_component_from_selection(),
            Command::InsertComponent => self.insert_latest_component(),
            Command::UpdateComponents => self.update_selected_components(),
            Command::UpdateAllComponents => self.update_all_components(),
            Command::AdoptComponent => self.adopt_selected_component(),
            Command::ResetComponent => self.reset_selected_components(),
            Command::DetachComponent => self.detach_selected_components(),
            Command::ComponentLibrary => self.toggle_components_library(),
            Command::RenumberPins => self.renumber_pins_selected(),
            Command::StopTracing => self.stop_tracing_selected(),
            Command::ChangeIconLook => self.change_icon_look_selected(),
            Command::ChangeShape => self.open_change_shape_panel(),
            Command::EditPinNote => self.edit_pin_note(),
            Command::InsertLane { after } => self.insert_lane_beside(after),
            Command::MoveLane { later } => self.move_lane(later),
            Command::Ungroup => self.ungroup_selected(),
            Command::Lock => self.set_locked(true),
            Command::Unlock => self.set_locked(false),
            Command::EditLink => self.open_link_editor(),
            Command::OpenLink => {
                if let Some(id) = self.selected.first().cloned() {
                    self.trigger_element_link(&id, tx);
                }
            }
            Command::RemoveLink => self.remove_selected_links(),
            Command::Hide => self.set_hidden(true),
            Command::Show => self.set_hidden(false),
            Command::BringToFront => self.reorder_selected(super::selection::Order::ToFront),
            Command::SendToBack => self.reorder_selected(super::selection::Order::ToBack),
            Command::BringForward => self.reorder_selected(super::selection::Order::Forward),
            Command::SendBackward => self.reorder_selected(super::selection::Order::Backward),
            Command::Align(align) => self.align_selected(align),
            Command::DistributeHorizontal => self.distribute_selected(true),
            Command::DistributeVertical => self.distribute_selected(false),
            Command::MatchWidth => self.match_size_selected(true, false),
            Command::MatchHeight => self.match_size_selected(false, true),
            Command::MatchSize => self.match_size_selected(true, true),
            Command::FlipHorizontal => self.flip_selected(true),
            Command::FlipVertical => self.flip_selected(false),
            Command::Nudge { dx, dy } => self.nudge_selected(dx, dy),
            Command::Copy => self.copy(tx),
            Command::Cut => self.cut(tx),
            Command::Paste => self.request_paste(tx, false),
            Command::PasteInPlace => self.request_paste(tx, true),
            Command::PasteAs => self.request_paste_as_menu(tx),
            Command::Duplicate => self.duplicate_selected(),
            Command::CopyStyle => self.copy_style(tx),
            Command::PasteStyle => self.request_paste_style(tx),
            Command::Fit { selection } => self.fit(selection),
            Command::ZoomTo(z) => self.zoom_to(z),
            Command::ZoomBy(f) => self.zoom_by(f),
            Command::ToggleMinimap => self.toggle_minimap(),
            Command::ToggleSmartSnap => self.toggle_smart_snap(),
            Command::ToggleHoldToShape => self.toggle_hold_to_shape(),
            Command::TogglePenPressure => self.toggle_pen_pressure(),
            Command::ToggleStrokeSmoothing => self.toggle_stroke_smoothing(),
            Command::ToggleAnimateFlow => self.toggle_animate_flow(),
            Command::AddConnectorFlow => self.add_flow_to_selected_connectors(),
            Command::AddGlowEffect => self.add_effect_to_selected(EffectKind::Glow),
            Command::AddTraceEffect => self.add_effect_to_selected(EffectKind::Trace),
            Command::ClearEffects => self.clear_effect(),
            Command::ToggleInspect => self.toggle_inspect_panel(),
            Command::InspectNext => self.inspect_next(),
            Command::InspectPrev => self.inspect_prev(),
            Command::ToggleAutoLayout => self.toggle_auto_layout(),
            Command::RerouteConnectors => self.reroute_connectors_only(),
            Command::UnpinSegment => {
                self.unpin_selected_segment();
            }
            Command::ToggleAutomation => self.toggle_automation_panel(),
            Command::OpenAutomationRecipes => self.open_automation_recipes(),
        }
    }

    pub(super) fn gesture_active(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn set_tool(&mut self, tool: Tool) {
        if self.modal != Modal::None {
            return;
        }
        if tool != self.tool {
            self.pending_connector = None;
            self.armed_stencil = None;
        }
        if tool == Tool::Scene {
            self.scenes_layer = true;
        }
        self.tool = tool;
        if tool != Tool::Select {
            self.selected.clear();
        }
    }

    /// `R`/`O` and the toolbar's shape buttons: insert the default size at the pointer, as a
    /// click with the tool active also does.
    fn insert_with_tool(&mut self) {
        if let Some(kind) = self.tool.shape_kind() {
            self.insert(kind);
        }
    }

    /// A right-click: selects the element under it (if any, and not already part of the
    /// selection) before showing the context menu at `window_point`.
    /// The index and stack size of the selected lane, when exactly one lane is selected and its
    /// stack can move.
    fn single_lane_position(&self) -> Option<(usize, usize)> {
        let [id] = self.selected.as_slice() else {
            return None;
        };
        crate::architecture::stack_position(&self.store.document, id).ok()
    }

    pub fn open_context_menu(&mut self, world: [f32; 2], window_point: [f32; 2]) {
        if self.modal != Modal::None || self.gesture_active() || self.presenting() {
            return;
        }
        let scenes_on = self.scenes_layer;
        let hit = crate::geometry::hit_where(&self.store.document, world[0], world[1], |e| {
            super::scene_edit::can_pick_with(scenes_on, e)
        });
        match hit {
            Some(id) if !self.selected.contains(&id) => self.selected = vec![id],
            Some(_) => {}
            None => self.selected.clear(),
        }
        self.popover = None;
        self.context_menu = Some(window_point);
    }
}

#[cfg(test)]
mod default_element_tests {
    use super::*;

    #[test]
    fn defaults_are_theme_adaptive_clean_boxes_and_unfilled() {
        let d = Defaults::default();
        assert_eq!(d.stroke, "auto");
        assert_eq!(d.hand, Hand::Sketch, "the pen still writes by hand");
        assert_eq!(d.shape.hand, Hand::Clean, "boxes are exact by default");
        assert_eq!(d.fill_style, FillStyle::None);
        assert_eq!(d.fill, "#eeebff");
    }

    #[test]
    fn boxes_are_unfilled_exact_and_take_the_stroke() {
        let d = Defaults {
            stroke: "#123456".into(),
            ..Defaults::default()
        };
        for kind in ["rect", "ellipse", "diamond", "triangle"] {
            let e = d.element(kind, 10.0, 20.0);
            assert_eq!(e.style.stroke, "#123456", "{kind} stroke");
            assert_eq!(e.style.fill, d.fill, "{kind} fill");
            assert_eq!(e.style.fill_style, FillStyle::None, "{kind} fill_style");
            assert_eq!(e.hand, None, "{kind} is drawn exactly");
        }
    }

    #[test]
    fn text_lines_and_arrows_take_the_stroke() {
        let d = Defaults {
            stroke: "#123456".into(),
            ..Defaults::default()
        };
        for kind in ["text", "line", "arrow", "freehand"] {
            assert_eq!(d.element(kind, 0.0, 0.0).style.stroke, "#123456", "{kind}");
        }
    }

    #[test]
    fn the_pen_width_and_hand_do_not_reach_boxes_or_connectors() {
        let d = Defaults {
            width: 16.0,
            hand: Hand::Loose,
            ..Defaults::default()
        };
        for kind in ["rect", "ellipse", "diamond", "triangle"] {
            let e = d.element(kind, 0.0, 0.0);
            assert_eq!(e.style.stroke_width, 1.5, "{kind} width");
            assert_eq!(e.hand, None, "{kind} keeps its own, clean hand");
        }
        for kind in ["line", "arrow"] {
            assert_eq!(d.element(kind, 0.0, 0.0).style.stroke_width, 1.5, "{kind}");
        }
        assert_eq!(d.element("freehand", 0.0, 0.0).style.stroke_width, 16.0);
        assert_eq!(d.element("freehand", 0.0, 0.0).hand, Some(Hand::Loose));
    }

    #[test]
    fn each_family_remembers_its_own_width_and_only_that() {
        let mut d = Defaults::default();
        d.set_width_for(Tool::Rect, 4.0);
        d.set_width_for(Tool::Arrow, 3.0);
        d.set_width_for(Tool::Highlighter, 22.0);
        d.set_width_for(Tool::Pen, 9.0);
        assert_eq!(d.width_for(Tool::Ellipse), 4.0, "shapes share one width");
        assert_eq!(d.width_for(Tool::Line), 3.0);
        assert_eq!(d.width_for(Tool::Highlighter), 22.0);
        assert_eq!(d.width_for(Tool::Pen), 9.0);
        assert_eq!(d.element("rect", 0.0, 0.0).style.stroke_width, 4.0);
        assert_eq!(d.element("freehand", 0.0, 0.0).style.stroke_width, 9.0);
    }

    #[test]
    fn hand_is_remembered_for_boxes_and_the_pen_separately() {
        let mut d = Defaults::default();
        assert_eq!(d.hand_for(Tool::Rect), Hand::Clean, "boxes start clean");
        d.set_hand_for(Tool::Diamond, Hand::Loose);
        assert_eq!(d.hand_for(Tool::Rect), Hand::Loose);
        assert_eq!(
            d.element("rect", 0.0, 0.0).hand,
            Some(Hand::Loose),
            "a picked shape hand is kept"
        );
        assert_eq!(d.hand_for(Tool::Pen), Hand::Sketch);
        d.set_hand_for(Tool::Pen, Hand::Mine);
        assert_eq!(d.hand_for(Tool::Ellipse), Hand::Loose);
        assert_eq!(d.element("freehand", 0.0, 0.0).hand, Some(Hand::Mine));
    }

    #[test]
    fn the_highlighter_keeps_its_own_colour_and_auto_means_its_yellow() {
        let mut d = Defaults::default();
        d.set_stroke_for(Tool::Pen, "#e03131");
        assert_eq!(d.stroke_for(Tool::Pen), "#e03131");
        assert_eq!(d.stroke_for(Tool::Highlighter), HIGHLIGHT_COLOUR);
        d.set_stroke_for(Tool::Highlighter, "auto");
        assert_eq!(d.stroke_for(Tool::Highlighter), HIGHLIGHT_COLOUR);
        assert_eq!(d.stroke_for(Tool::Pen), "#e03131");
    }
}
