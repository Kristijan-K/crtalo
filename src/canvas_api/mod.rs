//! Drawing tools shared by the editor MCP, the headless MCP, HTTP and the live canvas bridge: see
//! docs/next/contract.md. Nothing here knows about Rune windows; rendering, files and delivery are
//! behind [Host], so the tools can be tested as plain functions.
pub mod args;
pub mod auto_layout;
mod callouts;
mod chart_edit;
pub mod colour;
mod components;
mod content;
pub mod control;
pub mod copy_import;
#[cfg(test)]
mod crop_check;
mod diagram;
mod draft;
mod draw;
mod generate;
pub mod geometry;
pub mod inspect;
pub mod legacy;
pub mod live;
pub mod look;
pub mod look_views;
mod marks;
mod objects;
mod picture;
mod pins;
mod place;
pub mod plan;
pub(crate) mod project;
pub(crate) mod query;
pub mod render;
mod review;
mod revise;
pub mod rpc;
pub mod scenes;
mod schema;
pub mod scoped_script;
pub mod script;
pub(crate) mod script_layout;
pub(crate) mod script_ts;
pub mod segments;
mod shapes;
pub(crate) mod skill;
mod stamp;
mod state;
pub mod tidy;
mod timeline_edit;
mod work_mode;

pub use args::Problems;
pub use draft::{Change, Draft, Edit, Scope};
pub use schema::{editor_system, guide, instructions, prompt, prompts, tools};
pub use stamp::stamp_listing;

use crate::scene::{Document, Hand};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Which server offers the tools. It decides the tool list, scope rules and image sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Independent drawings on disk, used by chats and HTTP.
    Headless,
    /// A private run started from the editor.
    Editor,
    /// An open window that a chat was allowed to draw in.
    Live,
}

/// Every editing tool of the editor agent, whatever its working mode. Session tools (canvas_open,
/// list, export and so on) are not here: the editor works on the drawing already open in the window.
/// `read_skill` and `set_mode` belong to the agent itself.
pub const EDITOR_TOOLS: &[&str] = &[
    "get_state",
    "look",
    "inspect",
    "draw",
    "fill",
    "letter",
    "shapes",
    "diagram",
    "revise",
    "edit_content",
    "place",
    "picture",
    "generate_image",
    "pins",
    "callouts",
    "scenes",
    "stamps",
    "layout_align",
    "tidy",
    "auto_layout",
    "timeline_edit",
    "chart_edit",
    "components",
    "script",
    "finish",
    "read_skill",
    "set_mode",
];

/// What a person asked for. Each mode has its own instructions, tools and scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Pen strokes in stages, as a person draws.
    #[default]
    Draw,
    /// Marks over images, code or drawings, which stay as they are.
    Annotate,
    /// Shapes with bound connectors.
    Diagram,
    /// Clean up what is there.
    Tidy,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Draw, Mode::Annotate, Mode::Diagram, Mode::Tidy];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Draw => "draw",
            Mode::Annotate => "annotate",
            Mode::Diagram => "diagram",
            Mode::Tidy => "tidy",
        }
    }

    /// Picks a mode for a request that did not choose one.
    pub fn guess(request: &str) -> Mode {
        let words: Vec<String> = request
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_owned)
            .collect();
        let any = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
        if any(&[
            "annotate",
            "annotation",
            "annotations",
            "callout",
            "callouts",
        ]) {
            Mode::Annotate
        } else if any(&[
            "diagram",
            "flowchart",
            "flow",
            "chart",
            "architecture",
            "wireframe",
            "mockup",
            "boxes",
            "box",
            "schema",
            "erd",
            "sequence",
            "timeline",
            "mindmap",
            "graph",
            "pipeline",
            "org",
            "ui",
            "dashboard",
            "modal",
            "login",
            "table",
            "kanban",
            "swimlane",
            "uml",
        ]) {
            Mode::Diagram
        } else {
            Mode::Draw
        }
    }

    pub fn hand(self) -> Hand {
        match self {
            Mode::Draw | Mode::Annotate => Hand::Sketch,
            Mode::Diagram | Mode::Tidy => Hand::Clean,
        }
    }

    /// The tools a run in this mode may call.
    pub fn allowed(self) -> &'static [&'static str] {
        match self {
            Mode::Draw => &[
                "get_state",
                "draw",
                "fill",
                "letter",
                "look",
                "inspect",
                "revise",
                "edit_content",
                "shapes",
                "diagram",
                "place",
                "generate_image",
                "pins",
                "scenes",
                "callouts",
                "stamps",
                "picture",
                "timeline_edit",
                "chart_edit",
                "components",
                "script",
                "finish",
            ],
            Mode::Annotate => &[
                "get_state",
                "draw",
                "fill",
                "letter",
                "look",
                "inspect",
                "revise",
                "shapes",
                "diagram",
                "pins",
                "callouts",
                "script",
                "finish",
            ],
            Mode::Diagram => &[
                "get_state",
                "shapes",
                "diagram",
                "letter",
                "look",
                "inspect",
                "revise",
                "edit_content",
                "place",
                "generate_image",
                "pins",
                "scenes",
                "callouts",
                "stamps",
                "layout_align",
                "tidy",
                "auto_layout",
                "timeline_edit",
                "chart_edit",
                "components",
                "draw",
                "fill",
                "script",
                "finish",
            ],
            Mode::Tidy => &[
                "get_state",
                "inspect",
                "revise",
                "edit_content",
                "diagram",
                "layout_align",
                "tidy",
                "auto_layout",
                "scenes",
                "shapes",
                "timeline_edit",
                "chart_edit",
                "components",
                "draw",
                "fill",
                "letter",
                "look",
                "script",
                "finish",
            ],
        }
    }

    /// What a run in this mode may touch. `owned` are elements an earlier turn of the same
    /// session added, which a follow-up may change.
    pub fn scope(self, selection: &[String], owned: &[String]) -> Scope {
        let only =
            |ids: &[&[String]]| Edit::Only(ids.iter().flat_map(|l| l.iter().cloned()).collect());
        match self {
            Mode::Draw | Mode::Diagram => Scope {
                add: true,
                edit: only(&[selection, owned]),
                region: None,
            },
            Mode::Annotate => Scope {
                add: true,
                edit: only(&[owned]),
                region: None,
            },
            Mode::Tidy if selection.is_empty() => Scope {
                add: true,
                edit: Edit::All,
                region: None,
            },
            Mode::Tidy => Scope {
                add: false,
                edit: only(&[selection]),
                region: None,
            },
        }
    }

    /// The scope for a request about a region of the canvas: `selection` are the elements in it.
    /// Tidy with nothing in the region changes nothing (it would otherwise mean the whole canvas).
    /// Ask AI uses [editor_scope] instead; this older rule remains for the tests that pin it.
    #[cfg(test)]
    pub fn scope_in(
        self,
        selection: &[String],
        owned: &[String],
        region: Option<[f32; 4]>,
    ) -> Scope {
        let mut scope = self.scope(selection, owned);
        if region.is_some() && self == Mode::Tidy && selection.is_empty() {
            scope.edit = Edit::Only(owned.iter().cloned().collect());
        }
        scope.within(region)
    }
}

/// The scope of an Ask AI run, whatever the mode. The scope is the only limit on what a run may
/// touch: with no region and no selection the run may change anything and add anywhere; otherwise
/// it may add, and change only the selected or owned elements, and everything it adds or changes
/// must stay inside the region when there is one.
pub fn editor_scope(selection: &[String], owned: &[String], region: Option<[f32; 4]>) -> Scope {
    if region.is_none() && selection.is_empty() {
        return Scope {
            add: true,
            edit: Edit::All,
            region: None,
        };
    }
    Scope {
        add: true,
        edit: Edit::Only(selection.iter().chain(owned).cloned().collect()),
        region: None,
    }
    .within(region)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// What a tool sends back to the model.
#[derive(Clone, Debug, Default)]
pub struct ToolResult {
    pub value: Value,
    pub pictures: Vec<Picture>,
    pub error: bool,
}

impl ToolResult {
    pub fn ok(value: Value) -> Self {
        Self {
            value,
            ..Self::default()
        }
    }
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            value: json!({"error": message.into()}),
            error: true,
            ..Self::default()
        }
    }
    /// MCP tool result content.
    pub fn to_mcp(&self) -> Value {
        let mut content = vec![json!({"type":"text","text":self.value.to_string()})];
        for picture in &self.pictures {
            content.push(json!({"type":"image","data":STANDARD.encode(&picture.bytes),"mimeType":picture.mime}));
        }
        let mut value = json!({"content":content});
        if self.error {
            value["isError"] = json!(true);
        }
        value
    }
}

impl From<Problems> for ToolResult {
    fn from(problems: Problems) -> Self {
        Self {
            value: problems.to_json(),
            error: true,
            ..Self::default()
        }
    }
}

/// A picture of part of the canvas.
pub struct LookRequest<'a> {
    pub document: &'a Document,
    pub assets: &'a [PathBuf],
    pub frame: look::Frame,
    pub dark: bool,
    pub paper: Option<String>,
    pub grid: bool,
    /// Draw only these elements. Empty draws everything.
    pub only: Vec<String>,
}

/// Request to generate or edit an image with an image model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerateImageRequest {
    pub prompt: String,
    pub model: Option<String>,
    pub images: Vec<Vec<u8>>,
    pub aspect: Option<String>,
    pub resolution: Option<String>,
}

pub use crate::export::spec::Format as ExportFormat;

pub struct ExportRequest {
    pub format: ExportFormat,
    pub frame: look::Frame,
    pub dark: bool,
    pub paper: Option<String>,
    pub seconds: f64,
    pub show_tip: bool,
    /// Draw the app window frame, with its toolbar and panels, around the replay instead of the
    /// canvas alone. Off by default; for feature demos. A drawn frame, not a screen capture.
    /// See `render::chrome`.
    pub chrome: bool,
    /// Checked synthetic events replayed on a copy of the app: clicks, drags and keys.
    pub script: Vec<Value>,
    /// How a replay's camera moves: scenes, captions and what happens to unassigned elements.
    pub motion: crate::export::spec::Motion,
    /// A drawing speed multiplier for a video, when the length follows the pace rather than a
    /// chosen duration. None keeps the existing length-based timing.
    pub speed: Option<f32>,
    /// How a PDF is paged: one page, or one page per scene (see `export::pages`).
    pub pages: crate::export::spec::Pages,
    /// The exact size, and the scale, of each page of a PDF with a page per scene. A page keeps its
    /// scene's aspect, and fits inside the size when one is given.
    pub page_size: Option<[u32; 2]>,
    pub page_scale: Option<f32>,
}

/// The exact length in seconds of a speed-driven replay, computed before rendering so the frame
/// count and the plan she plays agree. A fixed camera gets half a second on the finished drawing.
pub fn speed_duration(
    document: &Document,
    motion: crate::export::spec::Motion,
    speed: f32,
    frame: look::Frame,
    dark: bool,
    mine: Option<&crate::ink::HandProfile>,
) -> f64 {
    let pace = crate::replay::ReplayPace::Speed(speed);
    if motion.scenes {
        let aspect = (frame.world[2] - frame.world[0]).max(1e-6)
            / (frame.world[3] - frame.world[1]).max(1e-6);
        crate::scene_plan::ScenePlan::new(
            document,
            pace,
            motion.scene_hold,
            mine,
            dark,
            aspect,
            frame.px[0] as f32,
            crate::scene_plan::Rest::Overview,
            motion.style,
        )
        .map_or(0.0, |plan| plan.duration() as f64)
    } else {
        f64::from(crate::replay::ReplayPlan::paced(document, pace, mine, dark).ink_duration()) + 0.5
    }
}

/// Where an image comes from.
pub enum ImageSource {
    Bytes(Vec<u8>),
    /// An absolute path on this computer. Only some hosts allow it.
    Path(PathBuf),
    /// An asset already used by the drawing.
    Asset(String),
}

/// Rendering, files and delivery for one draft.
pub trait Host {
    /// Renders PNG bytes.
    fn look(&mut self, request: &LookRequest) -> Result<Vec<u8>, String>;
    /// Writes a file and describes it.
    fn export(&mut self, _document: &Document, _request: &ExportRequest) -> Result<Value, String> {
        Err("Export is not available here".into())
    }
    fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String>;
    /// Stores an image beside the drawing and returns its asset name.
    fn place_image(&mut self, bytes: &[u8], extension: &str) -> Result<String, String>;
    /// Called after a change was accepted into the draft.
    fn strokes_added(&mut self, change: &Change);
    fn looked(&mut self, _world: geometry::Rect) {}
    /// The folder of saved stamps, for the stamps tool and \`place\` with a stamp.
    fn stamp_folder(&self) -> Option<std::path::PathBuf> {
        crate::stamps::dir()
    }
    /// Generates or edits an image with an image model, returning encoded image bytes.
    fn generate_image(&mut self, _request: &GenerateImageRequest) -> Result<Vec<u8>, String> {
        Err("Image generation is not available here".into())
    }
}

/// Runs one tool against a draft. The draft changes only when the result is not an error.
pub fn call(draft: &mut Draft, name: &str, arguments: &Value, host: &mut dyn Host) -> ToolResult {
    let mut arguments = args::arguments(arguments);
    let legacy = name.starts_with("canvas_");
    if !legacy
        && let Some(map) = arguments.as_object_mut()
        && let Some(expected) = map.remove("revision").filter(|v| !v.is_null())
        && expected
            .as_u64()
            .or_else(|| expected.as_str().and_then(|s| s.parse::<u64>().ok()))
            != Some(draft.revision)
    {
        return ToolResult::error(format!(
            "The drawing is at revision {}, not {expected}: it changed since you last saw it. Look again, then repeat the call with the new revision.",
            draft.revision
        ));
    }
    // 'preview' is a headless-dispatch argument, stripped there before this call. One
    // reaching a live or editor draft is refused by name instead of being silently
    // applied (those previews are a separate editor feature); 'preview: false' goes away.
    // auto_layout is the exception: its own preview:true is native plan-only semantics
    // (positions/routes, no mutation, no revision) in every mode — direct, editor,
    // live and inside scripts — and the general preview machinery must neither
    // intercept nor strip it (headless dispatch exempts it too). preview:false is an
    // ordinary applying layout call, handled by the tool itself.
    if name != "auto_layout"
        && let Some(map) = arguments.as_object_mut()
        && let Some(preview) = map.remove("preview")
    {
        if !preview.is_boolean() {
            return ToolResult::error("preview must be true or false");
        }
        if preview.as_bool() == Some(true) && draft.profile != Profile::Headless {
            return ToolResult::error(
                "preview:true is not supported here: previews are a headless-service feature. Run the edit as a headless preview and apply it with apply_preview, or run it normally.",
            );
        }
    }
    if draft.finished.is_some()
        && !matches!(name, "get_state" | "look" | "inspect" | "canvas_get_state")
    {
        // A repeated patch is answered with its receipt, so a retry stays harmless.
        if !(name == "canvas_apply_patch" && draft.receipt.is_some()) {
            return ToolResult::error(
                "This drawing was already finished. Do not call more tools; end your turn.",
            );
        }
    }
    // The editor agent has every editing tool in any working mode. A live run keeps the mode's list,
    // so it cannot reach set_mode or read_skill, which are not in any mode's list.
    let offered = match draft.profile {
        Profile::Headless => true,
        Profile::Editor => EDITOR_TOOLS.contains(&name),
        Profile::Live => draft.mode.allowed().contains(&name),
    };
    if !legacy && !offered {
        let list = match draft.profile {
            Profile::Editor => EDITOR_TOOLS.join(", "),
            _ => draft.mode.allowed().join(", "),
        };
        return ToolResult::error(format!(
            "{name} is not available in {} mode. Use: {list}",
            draft.mode.name(),
        ));
    }
    // A drawing that a newer build wrote is viewable, never editable: the same refusal the editor
    // gives, so an edit cannot drop what this build does not know.
    let components_read = name == "components"
        && matches!(
            arguments.get("op").and_then(Value::as_str),
            Some("list" | "get" | "export_library")
        );
    if !matches!(
        name,
        "get_state" | "look" | "inspect" | "canvas_get_state"
    )
        && !components_read
        && let Some(message) = crate::scene::read_only_refusal(&draft.document)
    {
        return ToolResult::error(message);
    }
    // A checkpoint, not a clone of the draft: accepting a change moves the old document
    // aside for rollback, and read-only calls (get_state, look, stamps) never clone two
    // whole documents just to run.
    let checkpoint = draft.checkpoint();
    let result = match name {
        "draw" => draw::draw(draft, &arguments, host),
        "fill" => draw::fill(draft, &arguments, host),
        "letter" => draw::letter(draft, &arguments, host),
        "look" => look::look(draft, &arguments, host),
        "revise" => revise::revise(draft, &arguments, host),
        "edit_content" => content::edit_content(draft, &arguments, host),
        "shapes" => shapes::shapes(draft, &arguments, host),
        "diagram" => diagram::diagram(draft, &arguments, host),
        "layout_align" => shapes::layout_align(draft, &arguments, host, true),
        "tidy" => tidy::tidy_tool(draft, &arguments, host),
        "auto_layout" => auto_layout::auto_layout_tool(draft, &arguments, host),
        "place" => place::place(draft, &arguments, host),
        "generate_image" => generate::generate_image(draft, &arguments, host),
        "pins" => pins::pins(draft, &arguments, host),
        "scenes" => scenes::scenes(draft, &arguments, host),
        "picture" => picture::picture(draft, &arguments, host),
        "callouts" => callouts::callouts(draft, &arguments, host),
        "stamps" => stamp::list(draft, &arguments, host),
        "timeline_edit" => timeline_edit::timeline_edit(draft, &arguments, host),
        "components" => components::components(draft, &arguments, host),
        "chart_edit" => chart_edit::chart_edit(draft, &arguments, host),
        "get_state" => state::get_state(draft, &arguments),
        "inspect" => inspect::inspect_tool(draft, &arguments),
        // Scoped scripts are dispatched by the editor MCP and live boundaries, which own
        // the per-job session; a direct call here has no session to run them in.
        "script" => Ok(ToolResult::error(
            "script runs through the scoped editor/live runner (ScopedScriptSession), not through call directly; nothing was changed",
        )),
        "finish" => state::finish(draft, &arguments),
        "canvas_get_state" => state::legacy_get_state(draft, &arguments),
        "canvas_layout_align" => shapes::layout_align(draft, &arguments, host, false),
        "canvas_apply_patch" => state::legacy_apply_patch(draft, &arguments, host),
        "read_skill" => work_mode::read_skill(&arguments),
        "set_mode" => work_mode::set_mode(draft, &arguments),
        other => Ok(ToolResult::error(format!("Unknown tool {other}"))),
    };
    match result {
        Ok(result) => {
            if result.error {
                draft.rollback(checkpoint);
            } else {
                draft.commit_checkpoint(checkpoint);
            }
            result
        }
        Err(problems) => {
            draft.rollback(checkpoint);
            problems.into()
        }
    }
}

type Outcome = Result<ToolResult, Problems>;

#[cfg(test)]
mod compat_tests;

#[cfg(test)]
mod example_tests;

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A host that renders nothing and remembers what it was told.
    #[derive(Default)]
    pub struct Recorder {
        pub changes: Vec<Change>,
        pub looks: Vec<geometry::Rect>,
        pub fail_render: bool,
        pub images: Vec<Vec<u8>>,
        /// Where stamps are read from. None: no stamps.
        pub stamps: Option<std::path::PathBuf>,
    }

    /// A drawing with a table, t1, of Month, Sales and Returns, and a bar chart, c1, linked to it.
    pub fn linked_chart() -> Draft {
        let mut table = crate::scene::Element::new("table", 500.0, 0.0);
        table.id = "t1".into();
        (table.w, table.h) = (200.0, 80.0);
        table.table = Some(crate::scene::TableData {
            rows: vec![
                vec!["Month".into(), "Sales".into(), "Returns".into()],
                vec!["Jan".into(), "10".into(), "2".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        let mut chart = crate::scene::Element::new("chart", 0.0, 0.0);
        chart.id = "c1".into();
        chart.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata_from t1\n".into(),
            reveal: None,
        });
        let document = crate::scene::Document {
            elements: vec![chart, table],
            ..Default::default()
        };
        Draft::new(document, 0, Profile::Headless, Mode::Draw)
    }

    /// Whether the chart `id` reads its data now.
    pub fn reads(d: &Draft, id: &str) -> bool {
        let find = |x: &str| d.document.elements.iter().find(|e| e.id == x);
        d.document
            .elements
            .iter()
            .find(|e| e.id == id)
            .is_some_and(|e| crate::chart::linked(e, &find).is_ok())
    }

    pub fn png(w: u32, h: u32) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 220, 240, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    impl Host for Recorder {
        fn look(&mut self, request: &LookRequest) -> Result<Vec<u8>, String> {
            if self.fail_render {
                return Err("no GPU".into());
            }
            Ok(png(request.frame.px[0], request.frame.px[1]))
        }
        fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String> {
            match source {
                ImageSource::Bytes(b) => Ok(b.clone()),
                _ => Err("not readable here".into()),
            }
        }
        fn place_image(&mut self, bytes: &[u8], extension: &str) -> Result<String, String> {
            self.images.push(bytes.to_vec());
            Ok(format!("sha256-{}.{extension}", "a".repeat(64)))
        }
        fn strokes_added(&mut self, change: &Change) {
            self.changes.push(change.clone());
        }
        fn looked(&mut self, world: geometry::Rect) {
            self.looks.push(world);
        }
        fn stamp_folder(&self) -> Option<std::path::PathBuf> {
            self.stamps.clone()
        }
        fn generate_image(&mut self, _request: &GenerateImageRequest) -> Result<Vec<u8>, String> {
            if self.fail_render {
                return Err("no generator".into());
            }
            Ok(png(32, 32))
        }
    }

    pub fn run(draft: &mut Draft, name: &str, args: Value) -> Value {
        let result = call(draft, name, &args, &mut Recorder::default());
        assert!(!result.error, "{name}: {}", result.value);
        result.value
    }

    pub fn fails(draft: &mut Draft, name: &str, args: Value) -> String {
        let result = call(draft, name, &args, &mut Recorder::default());
        assert!(result.error, "{name} should have failed: {}", result.value);
        result.value.to_string()
    }
}

#[cfg(test)]
mod editor_scope_tests {
    use super::*;
    use crate::scene::{Document, Element, Patch};

    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 100.0, 100.0);
        e
    }

    fn base() -> Document {
        let mut doc = Document::default();
        doc.elements.push(boxed("a", 0.0, 0.0));
        doc.elements.push(boxed("b", 400.0, 0.0));
        doc
    }

    fn change(id: &str, x: f32, y: f32) -> Patch {
        Patch {
            base_revision: 0,
            operation_id: "op".into(),
            summary: String::new(),
            delete_ids: Vec::new(),
            upsert_elements: vec![boxed(id, x, y)],
        }
    }

    const RECT: [f32; 4] = [-100.0, -100.0, 300.0, 300.0];

    #[test]
    fn whole_canvas_with_nothing_selected_may_change_and_add_anywhere() {
        let scope = editor_scope(&[], &[], None);
        assert_eq!(scope.edit, Edit::All);
        assert!(scope.add);
        assert_eq!(scope.region, None);
        // Annotate on the whole canvas may revise an existing element that nothing selected.
        assert!(scope.check(&base(), &change("b", 420.0, 0.0)).is_ok());
        assert!(scope.check(&base(), &change("new", 900.0, 900.0)).is_ok());
    }

    #[test]
    fn a_selection_may_not_edit_an_unselected_element() {
        let scope = editor_scope(&["a".into()], &[], Some(RECT));
        assert!(scope.check(&base(), &change("a", 10.0, 10.0)).is_ok());
        assert!(scope.check(&base(), &change("b", 420.0, 0.0)).is_err());
    }

    #[test]
    fn a_selection_may_add_inside_its_padded_rect_but_not_outside() {
        let doc = base();
        let scope = editor_scope(&["a".into()], &[], Some(RECT));
        assert!(scope.check(&doc, &change("new", 150.0, 150.0)).is_ok());
        assert!(scope.check(&doc, &change("new", 900.0, 900.0)).is_err());
    }

    #[test]
    fn an_owned_element_may_be_changed_within_the_region() {
        let scope = editor_scope(
            &["a".into()],
            &["b".into()],
            Some([-100.0, -100.0, 600.0, 300.0]),
        );
        assert!(scope.check(&base(), &change("b", 420.0, 0.0)).is_ok());
    }

    #[test]
    fn tidy_with_a_selection_may_add_inside_the_rect() {
        let scope = editor_scope(&["a".into()], &[], Some(RECT));
        assert!(scope.add);
        assert!(scope.check(&base(), &change("new", 150.0, 150.0)).is_ok());
    }

    #[test]
    fn an_empty_region_can_only_add_inside_it() {
        let scope = editor_scope(&[], &[], Some(RECT));
        assert!(scope.check(&base(), &change("new", 150.0, 150.0)).is_ok());
        assert!(scope.check(&base(), &change("new", 900.0, 900.0)).is_err());
        assert!(scope.check(&base(), &change("a", 10.0, 10.0)).is_err());
    }
}
