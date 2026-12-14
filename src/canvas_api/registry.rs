//! The canonical tool registry: the one typed table every surface is built from.
//!
//! Each entry names a tool once and says how every other surface treats it:
//! the MCP schema in `schema.rs` (whose builders stay authoritative for the
//! argument shapes), the draft dispatch in `mod.rs`, the headless service
//! routing in `headless/dispatch.rs`, the editor/live mode permissions, the
//! headless `id`/`revision` requirements, the PsychoScript bindings
//! (`canvas.<tool>`), and membership of the compact MCP profile. Nothing else
//! keeps an independent tool list: profile lists, mode lists, script tool
//! lists and the session-tool exemptions are all derived from [`ENTRIES`].
//!
//! Adding a tool is adding one entry here plus its schema builder in
//! `schema.rs` (see docs/features/registry.md). A builder whose `name` does
//! not match its entry, a duplicate name, or a builder missing for an
//! advertised profile fails the tests in this module.
use super::{Draft, Host, Mode, Outcome, Profile, ToolResult};
use serde_json::{Value, json};

/// One tool definition as a schema builder returns it: the MCP description,
/// annotations and argument schema. Builders in `schema.rs` stay the
/// authority for arguments; the registry only decides where the tool is
/// offered and how it is routed.
pub(crate) struct ToolDef {
    pub name: &'static str,
    pub title: &'static str,
    pub read_only: bool,
    pub destructive: bool,
    pub description: &'static str,
    pub schema: Value,
}

/// Builds one tool's definition for a profile (builders that do not vary by
/// profile ignore it).
pub(crate) type SchemaFn = fn(Profile) -> ToolDef;
/// Runs one tool against a draft (the `canvas_api::call` handlers).
pub(crate) type Handler = fn(&mut Draft, &Value, &mut dyn Host) -> Outcome;

/// How the headless service routes a call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HeadlessRoute {
    /// One drawing through `drawing_call` (the session tools that act on a
    /// saved drawing by id, or a live window).
    Draft,
    /// A catalogue/session action of the service itself.
    Session(SessionKind),
    /// Served by `service.rs` itself (`create_drawing`, `get_drawing`).
    Service,
    /// The `script` tool, only while scripting is enabled.
    Script,
    /// The on-demand full reference (`tool_reference`), served from the
    /// registry itself.
    Reference,
    /// Not a headless tool (editor-only tools and the legacy editor tools).
    None,
}

/// The session actions of the headless service.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionKind {
    Open,
    List,
    Stamps,
    Wait,
    OpenInEditor,
    Export,
    ImportCopy,
    ApplyPreview,
    /// The workspace operations (`op` names one); served by headless/workspace.rs.
    Workspace,
}

/// Whether a program may call the tool as `canvas.<name>(args)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScriptBinding {
    /// `canvas.<name>(args)`, the tool's own arguments minus id and revision.
    Tool,
    /// Reachable only through a shorthand or separately (`finish`, the
    /// session tools, `script` itself, editor-only tools).
    NotScriptable,
}

/// The headless `id`/`revision` contract of a tool. This drives both the
/// injected schema fields and the revision-required refusal in the service,
/// so the two cannot drift apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Revision {
    /// The tool carries its own arguments (session tools, stamps, script):
    /// no drawing `id`/`revision` is injected.
    Own,
    /// A drawing id is required; no revision (read-only tools).
    ReadOnly,
    /// A drawing id and the latest revision are required (edits).
    Edit,
    /// A drawing id is required and a revision is accepted when given
    /// (`finish`).
    EditOptional,
}

impl Revision {
    pub fn headless_id(self) -> bool {
        !matches!(self, Revision::Own)
    }
    pub fn headless_revision(self) -> bool {
        matches!(self, Revision::Edit)
    }
}

/// One registered tool.
pub struct Entry {
    pub name: &'static str,
    /// The schema builder in `schema.rs`; authoritative for arguments.
    pub schema: SchemaFn,
    /// The profiles whose `tools/list` advertises the tool.
    pub profiles: &'static [Profile],
    /// The working modes that may call it (live runs, and the mode lists the
    /// editor tests pin). Zero for tools no live run may call.
    pub modes: u8,
    /// The draft handler, when the tool runs against a draft.
    pub draft: Option<Handler>,
    /// How the headless service routes it.
    pub headless: HeadlessRoute,
    pub revision: Revision,
    pub script: ScriptBinding,
    /// Offered by the compact MCP profile (REVIEW section 5E).
    pub compact: bool,
    /// A legacy editor tool (`canvas_*`): reachable in the editor dispatch
    /// outside the mode lists, never advertised headless.
    pub legacy: bool,
}

pub const MODE_DRAW: u8 = 1;
pub const MODE_ANNOTATE: u8 = 2;
pub const MODE_DIAGRAM: u8 = 4;
pub const MODE_TIDY: u8 = 8;
pub const MODE_ALL: u8 = MODE_DRAW | MODE_ANNOTATE | MODE_DIAGRAM | MODE_TIDY;

fn mode_bit(mode: Mode) -> u8 {
    match mode {
        Mode::Draw => MODE_DRAW,
        Mode::Annotate => MODE_ANNOTATE,
        Mode::Diagram => MODE_DIAGRAM,
        Mode::Tidy => MODE_TIDY,
    }
}

const HEADLESS: &[Profile] = &[Profile::Headless];
const HEADLESS_EDITOR_LIVE: &[Profile] = &[Profile::Headless, Profile::Editor, Profile::Live];
const EDITOR_ONLY: &[Profile] = &[Profile::Editor];

use super::schema;
use super::{
    auto_layout, callouts, chart_edit, components, content, diagram, draw, generate, inspect, look,
    picture, pins, place, revise, scenes, shapes, stamp, state, tidy, timeline_edit, work_mode,
};

fn layout_align(draft: &mut Draft, args: &Value, host: &mut dyn Host) -> Outcome {
    shapes::layout_align(draft, args, host, true)
}
fn canvas_layout_align(draft: &mut Draft, args: &Value, host: &mut dyn Host) -> Outcome {
    shapes::layout_align(draft, args, host, false)
}
fn read_skill(draft: &mut Draft, args: &Value, _host: &mut dyn Host) -> Outcome {
    let _ = draft;
    work_mode::read_skill(args)
}
fn get_state_entry(draft: &mut Draft, args: &Value, _host: &mut dyn Host) -> Outcome {
    state::get_state(draft, args)
}
fn finish_entry(draft: &mut Draft, args: &Value, _host: &mut dyn Host) -> Outcome {
    state::finish(draft, args)
}
fn legacy_get_state_entry(draft: &mut Draft, args: &Value, _host: &mut dyn Host) -> Outcome {
    state::legacy_get_state(draft, args)
}
fn set_mode_entry(draft: &mut Draft, args: &Value, _host: &mut dyn Host) -> Outcome {
    work_mode::set_mode(draft, args)
}
fn inspect_entry(draft: &mut Draft, args: &Value, _host: &mut dyn Host) -> Outcome {
    inspect::inspect_tool(draft, args)
}
/// A direct `script` call on a draft: the scoped editor/live runner owns the per-job
/// session, so the shared draft dispatch only refuses it by name (as it did before the
/// registry). Headless script runs never reach the draft dispatch.
fn script_entry(_draft: &mut Draft, _args: &Value, _host: &mut dyn Host) -> Outcome {
    Ok(ToolResult::error(
        "script runs through the scoped editor/live runner (ScopedScriptSession), not through call directly; nothing was changed",
    ))
}

/// Every tool, in `tools/list` order. This table is the registry: schemas,
/// dispatch, permissions, script bindings and the compact profile are all
/// derived from it (see the module docs).
pub const ENTRIES: &[Entry] = &[
    Entry {
        name: "canvas_open",
        schema: schema::canvas_open_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::Open),
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "import_copy",
        schema: schema::import_copy_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::ImportCopy),
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "get_state",
        schema: schema::get_state_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(get_state_entry),
        headless: HeadlessRoute::Draft,
        revision: Revision::ReadOnly,
        script: ScriptBinding::Tool,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "draw",
        schema: schema::draw_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(draw::draw),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "fill",
        schema: schema::fill_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(draw::fill),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "letter",
        schema: schema::letter_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(draw::letter),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "shapes",
        schema: schema::shapes_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(shapes::shapes),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "diagram",
        schema: schema::diagram_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(diagram::diagram),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "look",
        schema: schema::look_tool_entry,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(look::look),
        headless: HeadlessRoute::Draft,
        revision: Revision::ReadOnly,
        script: ScriptBinding::Tool,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "revise",
        schema: schema::revise_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(revise::revise),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "edit_content",
        schema: schema::edit_content_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_DIAGRAM | MODE_TIDY,
        draft: Some(content::edit_content),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "place",
        schema: schema::place_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_DIAGRAM,
        draft: Some(place::place),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "pins",
        schema: schema::pins_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_ANNOTATE | MODE_DIAGRAM,
        draft: Some(pins::pins),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "scenes",
        schema: schema::scenes_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_DIAGRAM | MODE_TIDY,
        draft: Some(scenes::scenes),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "picture",
        schema: schema::picture_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW,
        draft: Some(picture::picture),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "callouts",
        schema: schema::callouts_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_ANNOTATE | MODE_DIAGRAM,
        draft: Some(callouts::callouts),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "stamps",
        schema: schema::stamps_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_DIAGRAM,
        draft: Some(stamp::list),
        headless: HeadlessRoute::Session(SessionKind::Stamps),
        revision: Revision::Own,
        script: ScriptBinding::Tool,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "stamp_add",
        schema: schema::stamp_add_tool,
        profiles: HEADLESS,
        // Headless only, so no working mode lists it (the mode lists are editor tools).
        modes: 0,
        draft: Some(stamp::stamp_add),
        headless: HeadlessRoute::Draft,
        // Reads the drawing and saves a stamp file: the drawing itself is not edited.
        revision: Revision::ReadOnly,
        // Not a canvas.* binding: it saves a stamp file outside the drawing, and a drawing run's
        // rollback must never claim to have undone that. It is the crtalo.stamp_add service function,
        // called in a service-level run (SERVICE_FUNCTIONS). The engines get their tool list with every
        // run, so a canvas binding would need no rebuild; the rule is the effect.
        script: ScriptBinding::NotScriptable,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "layout_align",
        schema: schema::layout_align_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DIAGRAM | MODE_TIDY,
        draft: Some(layout_align),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "tidy",
        schema: schema::tidy_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DIAGRAM | MODE_TIDY,
        draft: Some(tidy::tidy_tool),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "inspect",
        schema: schema::inspect_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(inspect_entry),
        headless: HeadlessRoute::Draft,
        revision: Revision::ReadOnly,
        script: ScriptBinding::Tool,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "timeline_edit",
        schema: schema::timeline_edit_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_DIAGRAM | MODE_TIDY,
        draft: Some(timeline_edit::timeline_edit),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "chart_edit",
        schema: schema::chart_edit_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_DIAGRAM | MODE_TIDY,
        draft: Some(chart_edit::chart_edit),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "components",
        schema: schema::components_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DRAW | MODE_DIAGRAM | MODE_TIDY,
        draft: Some(components::components),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "finish",
        schema: schema::finish_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(finish_entry),
        headless: HeadlessRoute::Draft,
        revision: Revision::EditOptional,
        // canvas.finish is a check in a headless run and the terminal step of an editor or live run.
        script: ScriptBinding::Tool,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "export",
        schema: schema::export_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::Export),
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "workspace",
        schema: schema::workspace_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::Workspace),
        // Each operation carries its own arguments (`op`, a workspace id, a begin area).
        revision: Revision::Own,
        // Reached as crtalo.workspace.<op>(args) in a service-level run (SERVICE_FUNCTIONS), never as canvas.*.
        script: ScriptBinding::NotScriptable,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "wait",
        schema: schema::wait_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::Wait),
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "list",
        schema: schema::list_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::List),
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "open_in_editor",
        schema: schema::open_in_editor_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::OpenInEditor),
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "apply_preview",
        schema: schema::apply_preview_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Session(SessionKind::ApplyPreview),
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "create_drawing",
        schema: schema::create_drawing_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Service,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "get_drawing",
        schema: schema::get_drawing_tool,
        profiles: HEADLESS,
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Service,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    Entry {
        name: "generate_image",
        schema: schema::generate_image_tool,
        profiles: EDITOR_ONLY,
        modes: MODE_DRAW | MODE_DIAGRAM,
        draft: Some(generate::generate_image),
        headless: HeadlessRoute::None,
        revision: Revision::Edit,
        // Generation is granted by the host: a scoped script reaches it only in the editor agent's run.
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "read_skill",
        schema: schema::read_skill_tool,
        profiles: EDITOR_ONLY,
        modes: 0,
        draft: Some(read_skill),
        headless: HeadlessRoute::None,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "set_mode",
        schema: schema::set_mode_tool,
        profiles: EDITOR_ONLY,
        modes: 0,
        draft: Some(set_mode_entry),
        headless: HeadlessRoute::None,
        revision: Revision::Own,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "canvas_get_state",
        schema: schema::canvas_get_state_tool,
        profiles: EDITOR_ONLY,
        modes: 0,
        draft: Some(legacy_get_state_entry),
        headless: HeadlessRoute::None,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: false,
        legacy: true,
    },
    Entry {
        name: "canvas_layout_align",
        schema: schema::canvas_layout_align_tool,
        profiles: EDITOR_ONLY,
        modes: 0,
        draft: Some(canvas_layout_align),
        headless: HeadlessRoute::None,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: false,
        legacy: true,
    },
    Entry {
        name: "canvas_apply_patch",
        schema: schema::canvas_apply_patch_tool,
        profiles: EDITOR_ONLY,
        modes: 0,
        draft: Some(state::legacy_apply_patch),
        headless: HeadlessRoute::None,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: false,
        legacy: true,
    },
    Entry {
        name: "auto_layout",
        schema: schema::auto_layout_tool,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_DIAGRAM | MODE_TIDY,
        draft: Some(auto_layout::auto_layout_tool),
        headless: HeadlessRoute::Draft,
        revision: Revision::Edit,
        script: ScriptBinding::Tool,
        compact: false,
        legacy: false,
    },
    Entry {
        name: "script",
        schema: schema::script_tool_entry,
        profiles: HEADLESS_EDITOR_LIVE,
        modes: MODE_ALL,
        draft: Some(script_entry),
        headless: HeadlessRoute::Script,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: true,
        legacy: false,
    },
    // Not advertised in any profile: discovery moved into JavaScript (canvas.help, script_checks.rs).
    // The entry stays so the reference table and the reference answer still describe it.
    Entry {
        name: "tool_reference",
        schema: schema::tool_reference_tool,
        profiles: &[],
        modes: 0,
        draft: None,
        headless: HeadlessRoute::Reference,
        revision: Revision::Own,
        script: ScriptBinding::NotScriptable,
        compact: false,
        legacy: false,
    },
];

/// The script-only shorthands a program gets beside `canvas.<tool>`: names
/// that are not MCP tools but travel through the same registry-checked
/// dispatch. `erase` deletes through `revise`; the rest read the draft.
pub const SCRIPT_EXTRAS: &[&str] = &["erase", "state", "element", "ids", "query"];

/// Whether a service function changes anything outside the drawing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    /// Reads only (a catalogue, a job's state, a stamp listing, a reference file). Any run may call it.
    ReadOnly,
    /// Writes a file, a drawing, a job or a window, or applies a preview. A drawing run refuses it:
    /// its rollback could not undo the outside change, so it runs in its own service-level script.
    Outside,
}

/// One service function a program calls as `crtalo.<js>(args)`: the registry tool whose handler answers
/// it, its arguments as that tool takes them, and its effect. Dotted names nest (`preview.apply` is
/// `crtalo.preview.apply`). The engines bind every name with every run (`services`).
pub struct ServiceFn {
    pub js: &'static str,
    pub tool: &'static str,
    pub effect: Effect,
}

/// The service functions. `preview.discard` is `apply_preview` with `discard: true`, and `skill` takes
/// a file name (or `{file}`), as `read_skill` does.
pub const SERVICE_FUNCTIONS: &[ServiceFn] = &[
    ServiceFn {
        js: "open",
        tool: "canvas_open",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "list",
        tool: "list",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "import_copy",
        tool: "import_copy",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "create_drawing",
        tool: "create_drawing",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "job",
        tool: "get_drawing",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "wait",
        tool: "wait",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "export",
        tool: "export",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "open_in_editor",
        tool: "open_in_editor",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "preview.apply",
        tool: "apply_preview",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "preview.discard",
        tool: "apply_preview",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "stamps",
        tool: "stamps",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "stamp_add",
        tool: "stamp_add",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "skill",
        tool: "read_skill",
        effect: Effect::ReadOnly,
    },
    // Workspaces (docs/next/script-workspaces.md section 3). begin, commit and discard change state outside a
    // drawing transaction, so a drawing run refuses them; list and status only read.
    ServiceFn {
        js: "workspace.begin",
        tool: "workspace",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "workspace.commit",
        tool: "workspace",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "workspace.discard",
        tool: "workspace",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "workspace.list",
        tool: "workspace",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "workspace.status",
        tool: "workspace",
        effect: Effect::ReadOnly,
    },
    // Background jobs and saved script recipes (headless/service_jobs.rs, headless/service_recipes.rs). They are
    // answered by the script tool's own service handlers, so each names `script`. Starting, cancelling, saving
    // and deleting change something outside the drawing; listing and reading do not.
    ServiceFn {
        js: "jobs.script",
        tool: "script",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "jobs.cancel",
        tool: "script",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "jobs.list",
        tool: "script",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "recipes.save",
        tool: "script",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "recipes.list",
        tool: "script",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "recipes.get",
        tool: "script",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "recipes.delete",
        tool: "script",
        effect: Effect::Outside,
    },
    ServiceFn {
        js: "recipes.run",
        tool: "script",
        effect: Effect::Outside,
    },
    // crtalo.ask pauses a drawing run until its answer comes back, and crtalo.runs.list shows the paused runs
    // (headless/pause.rs). Only the TypeScript engine pauses: the engine answers `ask` itself, so a service call
    // reaches the Rust engine's refusal. Both read: a paused run is saved, and nothing it holds is written.
    ServiceFn {
        js: "ask",
        tool: "script",
        effect: Effect::ReadOnly,
    },
    ServiceFn {
        js: "runs.list",
        tool: "script",
        effect: Effect::ReadOnly,
    },
];

/// The service function names a run binds, in table order (`crtalo.<name>`, dotted for nested ones).
pub fn service_names() -> Vec<&'static str> {
    SERVICE_FUNCTIONS.iter().map(|f| f.js).collect()
}

/// The service function called `js`, if there is one.
pub fn service_fn(js: &str) -> Option<&'static ServiceFn> {
    SERVICE_FUNCTIONS.iter().find(|f| f.js == js)
}

/// One function of the validation toolkit a program calls as `canvas.<name>` beside the tools
/// (docs/next/script-workspaces.md sections 4 and 5). Not an MCP tool: `script_checks` answers it
/// inside a run, for both engines and for editor and live runs.
pub struct ScriptFunction {
    /// The name a program calls. A dotted name is nested: `spec.set` is `canvas.spec.set`.
    pub name: &'static str,
    /// One line for `canvas.help()`.
    pub summary: &'static str,
    /// A short JavaScript example, as a program would write it.
    pub example: &'static str,
}

/// The validation toolkit's functions, in the order `canvas.help()` lists them.
pub const SCRIPT_FUNCTIONS: &[ScriptFunction] = &[
    ScriptFunction {
        name: "savepoint",
        summary: "Marks the run's draft; returns an id for restore and diff. Lives only in this run.",
        example: "const sp = canvas.savepoint(); canvas.revise({ delete: ['old'] }); canvas.restore(sp);",
    },
    ScriptFunction {
        name: "restore",
        summary: "Puts the draft back to a savepoint of this run (later savepoints are dropped); the run goes on.",
        example: "canvas.restore(sp)",
    },
    ScriptFunction {
        name: "diff",
        summary: "Element ids added, modified and deleted since a savepoint: { added, modified, deleted }.",
        example: "const changed = canvas.diff(sp); return changed.added.length",
    },
    ScriptFunction {
        name: "applyFixes",
        summary: "Applies the fix each inspect finding carries; options.codes limits it. A failing fix does not stop the rest.",
        example: "const r = canvas.inspect({ min_severity: 'blocking' }); return canvas.applyFixes(r.findings, { codes: ['text_clipped'] })",
    },
    ScriptFunction {
        name: "score",
        summary: "One number for the drawing's findings (lower is better), with counts by code and severity.",
        example: "return canvas.score({ weights: { blocking: 10, warning: 2 } }).score",
    },
    ScriptFunction {
        name: "expect",
        summary: "Declarative checks: ids_exist, arrow, no_codes, inside, colours_used, label_contains. Returns { passed, checks }.",
        example: "return canvas.expect({ checks: [{ check: 'arrow', from: 'a', to: 'b' }, { check: 'no_codes', codes: ['text_clipped'] }] }).passed",
    },
    ScriptFunction {
        name: "spec.set",
        summary: "Saves a checklist (the expect format) with the drawing. finish refuses until it passes; null clears it.",
        example: "canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['title'] }] })",
    },
    ScriptFunction {
        name: "spec.get",
        summary: "The saved checklist, or null.",
        example: "return canvas.spec.get()",
    },
    ScriptFunction {
        name: "spec.check",
        summary: "Runs the saved checklist now: { passed, checks }.",
        example: "return canvas.spec.check().passed",
    },
    ScriptFunction {
        name: "graph",
        summary: "The diagram as nodes, edges, open and broken connectors, orphans, cycles and components.",
        example: "const g = canvas.graph(); return { orphans: g.orphans, cycles: g.cycles }",
    },
    ScriptFunction {
        name: "texts",
        summary: "Every label and text with its element id and box, for completeness and spelling checks.",
        example: "return canvas.texts().map(t => t.text)",
    },
    ScriptFunction {
        name: "pixels",
        summary: "Image statistics of a crop, without a picture: ink coverage and bounds, colours, blank areas, contrast.",
        example: "return canvas.pixels({ crop: 'drawing' }).coverage",
    },
    ScriptFunction {
        name: "handoff",
        summary: "Return it from the program to end the run as needs_decision, with a question, findings, what was tried and crop pictures.",
        example: "return canvas.handoff({ question: 'Shrink the labels or widen the page?', findings: [], tried: ['wrap at 3 lines'] })",
    },
    ScriptFunction {
        name: "validate",
        summary: "Dry-runs one tool call's arguments on a copy of the draft: { ok, problems, warnings }. Changes nothing.",
        example: "return canvas.validate('shapes', { shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [80, 40] }] }).ok",
    },
    ScriptFunction {
        name: "help",
        summary: "help() lists the functions; help('name') gives a tool's arguments and an example.",
        example: "return canvas.help('shapes').example",
    },
];

/// The validation toolkit's function names, in table order.
pub fn function_names() -> Vec<&'static str> {
    SCRIPT_FUNCTIONS.iter().map(|f| f.name).collect()
}

/// Whether `name` is one of the validation toolkit's functions (`spec.set` included).
pub fn is_script_function(name: &str) -> bool {
    SCRIPT_FUNCTIONS.iter().any(|f| f.name == name)
}

/// The entry for a tool name, if one is registered.
pub fn find(name: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.name == name)
}

/// Whether a profile's `tools/list` advertises the entry (before the
/// compact profile and the scripting gate are applied).
pub fn advertised(entry: &Entry, profile: Profile) -> bool {
    entry.profiles.contains(&profile)
}

/// The tools an editor run may call: the editor-advertised, non-legacy tools.
/// (The legacy `canvas_*` tools are granted separately, as before.)
pub fn editor_names() -> Vec<&'static str> {
    ENTRIES
        .iter()
        .filter(|e| advertised(e, Profile::Editor) && !e.legacy)
        .map(|e| e.name)
        .collect()
}

/// The legacy editor tools (`canvas_*`).
#[cfg(test)]
pub fn legacy_names() -> Vec<&'static str> {
    ENTRIES
        .iter()
        .filter(|e| e.legacy)
        .map(|e| e.name)
        .collect()
}

/// The tools a run in this working mode may call (the live lists).
pub fn mode_names(mode: Mode) -> Vec<&'static str> {
    let bit = mode_bit(mode);
    ENTRIES
        .iter()
        .filter(|e| e.modes & bit != 0)
        .map(|e| e.name)
        .collect()
}

/// The tools a program may call as `canvas.<name>(args)`, in registry order.
/// The Rust engine, the TypeScript engine (sent with every run) and the
/// reference tables all use this one list.
pub fn script_names() -> Vec<&'static str> {
    ENTRIES
        .iter()
        .filter(|e| e.script == ScriptBinding::Tool && e.draft.is_some())
        .map(|e| e.name)
        .collect()
}

/// The names the engines bind as `canvas.<tool>` functions through the
/// generic tool call: the script tools plus `erase`, which deletes through
/// `revise`. (The other extras — `state`, `element`, `ids`, `query` — are
/// shorthand functions with their own shapes, bound separately.) This is
/// the list sent to the TypeScript engine with every run.
pub fn engine_tool_names() -> Vec<&'static str> {
    let mut names = script_names();
    names.push("erase");
    // The validation toolkit's flat functions. A dotted name (`spec.set`) is a member of a
    // namespace object the engines build themselves, so it is not a flat binding.
    names.extend(
        SCRIPT_FUNCTIONS
            .iter()
            .map(|f| f.name)
            .filter(|name| !name.contains('.')),
    );
    names
}

/// Whether `name` is a script-callable tool or one of the script extras.
pub fn script_callable(name: &str) -> bool {
    script_names().contains(&name) || SCRIPT_EXTRAS.contains(&name) || is_script_function(name)
}

/// The environment value that picks the MCP surface (see [`Surface`]).
pub const COMPACT_ENV: &str = "CRTALO_MCP_PROFILE";

/// Which tools a server lists and accepts. `Script`, the default, lists and accepts only `script`:
/// every drawing action is a JavaScript function inside it (`canvas.<tool>`, `crtalo.<fn>`). `Full`
/// and `Compact` are the earlier direct surfaces, kept for tests and the bench, reached only by an
/// explicit `CRTALO_MCP_PROFILE=full` or `compact`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Script,
    Compact,
    Full,
}

impl Surface {
    fn key(self) -> u8 {
        match self {
            Surface::Script => 0,
            Surface::Compact => 1,
            Surface::Full => 2,
        }
    }
}

/// The surface a `CRTALO_MCP_PROFILE` value selects: `full` and `compact` select those, and anything
/// else (unset, empty, `script`) selects the script-only surface.
pub fn surface_of(setting: &str) -> Surface {
    match setting.trim().to_ascii_lowercase().as_str() {
        "full" => Surface::Full,
        "compact" => Surface::Compact,
        _ => Surface::Script,
    }
}

#[cfg(not(test))]
fn surface_setting() -> String {
    std::env::var(COMPACT_ENV).unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    static FORCED_SURFACE: std::cell::Cell<Option<Surface>> = const { std::cell::Cell::new(None) };
}

/// Tests: force the surface on this thread (None restores the environment; with neither a forced
/// surface nor a setting, tests run the full surface the existing suites were written against).
#[cfg(test)]
pub fn force_surface(surface: Option<Surface>) {
    FORCED_SURFACE.with(|f| f.set(surface));
}

/// Tests: a surface pinned on this thread until the guard is dropped, which then restores the
/// previous forced choice. The skill validator and the example replays pin the full surface, the
/// one whose tool list they check.
#[cfg(test)]
pub(crate) struct PinnedSurface(Option<Surface>);

#[cfg(test)]
pub(crate) fn pin_surface(surface: Surface) -> PinnedSurface {
    let previous = FORCED_SURFACE.with(std::cell::Cell::get);
    force_surface(Some(surface));
    PinnedSurface(previous)
}

#[cfg(test)]
impl Drop for PinnedSurface {
    fn drop(&mut self) {
        force_surface(self.0);
    }
}

/// Tests: force the compact setting on this thread (`true` is the compact surface, `false` the full one).
#[cfg(test)]
pub fn force_compact(on: Option<bool>) {
    force_surface(on.map(|on| if on { Surface::Compact } else { Surface::Full }));
}

#[cfg(test)]
fn surface_setting() -> String {
    match FORCED_SURFACE.with(std::cell::Cell::get) {
        Some(Surface::Compact) => "compact".into(),
        Some(Surface::Full) => "full".into(),
        Some(Surface::Script) => "script".into(),
        None => std::env::var(COMPACT_ENV).unwrap_or_else(|_| "full".into()),
    }
}

/// The surface in effect for this process.
pub fn surface() -> Surface {
    surface_of(&surface_setting())
}

/// The compact profile was asked for (`CRTALO_MCP_PROFILE=compact`).
pub fn compact_requested() -> bool {
    surface() == Surface::Compact
}

/// The one tool a script-only server lists and accepts.
pub const SCRIPT_TOOL: &str = "script";

/// The refusal for a direct tool call on the script-only surface: every name but `script`, including
/// names a client holds from an earlier cached list. None when the call may proceed (always, on the
/// full and compact surfaces). The message names the JavaScript form of the call.
pub fn direct_refusal(name: &str) -> Option<String> {
    if surface() != Surface::Script || name == SCRIPT_TOOL {
        return None;
    }
    let how = match SERVICE_FUNCTIONS.iter().find(|f| f.tool == name) {
        Some(function) => format!("crtalo.{}(args)", function.js),
        None if name.starts_with("canvas_") => format!(
            "canvas.{}(args) for the drawing tool it names",
            name.trim_start_matches("canvas_")
        ),
        None => format!("canvas.{name}(args)"),
    };
    Some(format!(
        "Crtalo is script-only: call script with JavaScript, e.g. canvas.<tool>(...) / crtalo.<fn>(...). {name} is not a tool on this server; write it as {how} inside a script call."
    ))
}

/// Whether the compact profile is in effect for a profile. It is a headless
/// scripting surface, so it applies only there, and only while scripting is
/// on: without `script` the compact list would strand the client with none
/// of the drawing tools, so it falls back to the full list (the safe
/// fallback). The full list stays available through `tool_reference`.
pub fn compact_effective(profile: Profile) -> bool {
    profile == Profile::Headless && compact_requested() && super::script::enabled()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BuildOpts {
    compact: bool,
    include_script: bool,
}

/// The editor agent's direct tools: perception plus agent controls. Every edit
/// goes through the scoped `script` tool instead (the script-first agent), so
/// no other editing tool is listed directly for the editor profile — they
/// stay reachable as canvas.<tool> calls inside programs.
const EDITOR_DIRECT: &[&str] = &[
    "get_state",
    "look",
    "inspect",
    "finish",
    "generate_image",
    "read_skill",
    "set_mode",
];

/// Whether the `script` tool is listed for this profile in this process:
/// headless keeps its own opt-in; editor and live follow the agent gate (on
/// by default, an explicit off value turns it off).
pub fn script_listed(profile: Profile) -> bool {
    match profile {
        Profile::Headless => super::script::enabled(),
        Profile::Editor | Profile::Live => super::scoped_script::agent_enabled(),
    }
}

fn build(profile: Profile, opts: BuildOpts) -> Vec<Value> {
    let mut out = Vec::new();
    // Script-first is only a narrowing while the script tool is listed: with
    // CRTALO_SCRIPT set to an explicit off value the editor would otherwise
    // advertise zero editing tools (direct edits stripped, script gated off),
    // stranding Ask AI. Fall back to the full advertised surface then, like
    // the compact headless fallback does.
    let script_first = profile == Profile::Editor && opts.include_script;
    for entry in ENTRIES {
        if !advertised(entry, profile) {
            continue;
        }
        // The editor agent is script-first: it lists only perception and agent
        // controls directly, and every edit goes through the scoped `script`
        // tool as canvas.<tool> calls. The `script` entry itself still passes
        // through its gate below.
        if script_first
            && !EDITOR_DIRECT.contains(&entry.name)
            && !matches!(entry.headless, HeadlessRoute::Script)
        {
            continue;
        }
        let gated = match entry.headless {
            // The script tool is listed only while scripting is on.
            HeadlessRoute::Script => !opts.include_script,
            // The reference tool is listed only in the compact profile: in
            // the full profile `tools/list` already is the reference.
            HeadlessRoute::Reference => !opts.compact,
            _ => false,
        };
        if gated || (opts.compact && !entry.compact) {
            continue;
        }
        let def = (entry.schema)(profile);
        debug_assert_eq!(def.name, entry.name, "schema builder for {}", entry.name);
        out.push(render(entry, profile, def));
    }
    out
}

fn render(entry: &Entry, profile: Profile, mut def: ToolDef) -> Value {
    if profile == Profile::Headless && entry.revision.headless_id() {
        let schema = &mut def.schema;
        if let Some(props) = schema["properties"].as_object_mut() {
            props.insert(
                "id".into(),
                json!({"type":"string","description":"Drawing id"}),
            );
            if entry.name == "letter" {
                props.insert(
                    "element_id".into(),
                    json!({"type":"string","description":"Optional element id"}),
                );
            }
            if entry.revision.headless_revision() || entry.revision == Revision::EditOptional {
                props.insert(
                    "revision".into(),
                    json!({"type":"integer","description":"Latest revision"}),
                );
            }
        }
        let mut required: Vec<Value> = vec![json!("id")];
        if entry.revision.headless_revision() {
            required.push(json!("revision"));
        }
        if let Some(Value::Array(more)) = schema.get("required") {
            for item in more {
                if !required.contains(item) {
                    required.push(item.clone());
                }
            }
        }
        schema["required"] = json!(required);
    }
    json!({
        "name": def.name,
        "title": def.title,
        "description": def.description,
        "inputSchema": def.schema,
        "annotations": {
            "readOnlyHint": def.read_only,
            "destructiveHint": def.destructive,
            "idempotentHint": def.read_only,
            "openWorldHint": false,
        }
    })
}

/// MCP tool definitions for one server, with the compact profile applied
/// when it is in effect for the headless server.
pub fn tools(profile: Profile) -> Vec<Value> {
    if surface() == Surface::Script {
        // One tool, always: with scripting off it still lists, and every call fails closed.
        let entry = find(SCRIPT_TOOL).expect("the script tool is registered");
        return vec![render(entry, profile, (entry.schema)(profile))];
    }
    build(
        profile,
        BuildOpts {
            compact: compact_effective(profile),
            include_script: script_listed(profile),
        },
    )
}

/// The full (never compact) tool definitions for a profile, as `tools/list`
/// would show them with the compact profile off. [`full_fingerprint`] and the
/// `tool_reference` discovery tool are built from these, so they stay stable
/// whatever surface the client was offered. `include_script` adds the
/// script tool's definition even while scripting is off, for a complete
/// reference.
pub fn full_tools(profile: Profile, include_script: bool) -> Vec<Value> {
    build(
        profile,
        BuildOpts {
            compact: false,
            include_script: include_script || script_listed(profile),
        },
    )
}

/// The sha256 of one `tools/list` result, `{"tools": [...]}`, as canonical
/// JSON (object keys sorted at every level), hex encoded. This is the whole
/// fingerprint computation: callers pass the exact list a server advertises
/// (see [`tools`]) or the full list (see [`full_tools`]), never a capabilities
/// payload, so digesting cannot recurse into capability discovery.
fn hash_tools(list: &[Value]) -> String {
    let result = json!({"tools": list});
    crate::version::sha256_hex(&crate::version::canonical_json(&result))
}

/// The fingerprint of the tool list a profile's server actually advertises
/// right now: the compact list while the compact profile is in effect for
/// the headless server, the full list otherwise, with the `script` tool
/// present exactly while scripting is enabled for that profile's process.
/// A full/compact switch and a scripting flip therefore change it, which is
/// what a client caching `tools/list` needs. Clients compare it with the
/// fingerprint in `get_state` capabilities to detect a stale cached list.
pub fn fingerprint(profile: Profile) -> String {
    list_facts(profile).advertised_hash.clone()
}

/// The fingerprint of a profile's full (never compact) advertised list. It
/// stays stable across the compact selection, so it identifies the complete
/// tool surface a compact client reaches through `tool_reference` and
/// `script`; it still follows the scripting gate, because the full list
/// itself lists `script` only while scripting is on.
pub fn full_fingerprint(profile: Profile) -> String {
    list_facts(profile).full_hash.clone()
}

/// The advertised/full names and hashes of one profile's tool lists, cached
/// behind the gates that decide them (compact in effect, scripting on for
/// the list builders). Building every schema and hashing the ~66 KB result
/// on each `get_state` would make capability discovery in a polling loop
/// re-serialize the whole tool surface every call; the builders are pure
/// functions of the profile, so keying on the gate outcomes is exact, test
/// forces included. `tools()` itself always builds a fresh list.
#[derive(Clone)]
struct ListFacts {
    advertised_names: Vec<String>,
    advertised_hash: String,
    full_hash: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FactsKey {
    profile: u8,
    surface: u8,
    script: bool,
}

fn list_facts(profile: Profile) -> ListFacts {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<FactsKey, ListFacts>>> = OnceLock::new();
    let key = FactsKey {
        profile: match profile {
            Profile::Headless => 0,
            Profile::Editor => 1,
            Profile::Live => 2,
        },
        surface: surface().key(),
        script: script_listed(profile),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(held) = cache.lock()
        && let Some(facts) = held.get(&key)
    {
        return facts.clone();
    }
    let advertised = tools(profile);
    let full = full_tools(profile, false);
    let facts = ListFacts {
        advertised_hash: hash_tools(&advertised),
        full_hash: hash_tools(&full),
        advertised_names: tool_names(&advertised),
    };
    if let Ok(mut held) = cache.lock() {
        held.insert(key, facts.clone());
    }
    facts
}

/// The names of one built tool list, in `tools/list` order.
fn tool_names(list: &[Value]) -> Vec<String> {
    list.iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect()
}

/// How long the TypeScript engine's saved session (its top-level
/// declarations) lives, for one executor. A headless drawing keeps its
/// session in a sidecar file beside the drawing, so it survives the service;
/// an editor or live run keeps it only in memory for the length of the job
/// (one `ScopedScriptSession`), so it dies with the job. The Rust fallback
/// has no saved session at all.
fn session_lifetime(profile: Profile, engine: &str) -> &'static str {
    if engine != "ts" {
        return "none";
    }
    match profile {
        Profile::Headless => "file-sidecar",
        Profile::Editor | Profile::Live => "job",
    }
}

/// The bound script tools a direct call may actually make in this profile
/// and mode: the engine bindings ([`engine_tool_names`]) narrowed by the
/// same gates `call` applies. A headless draft offers every registered tool
/// (the compact profile gates the MCP surface, not inner script calls), an
/// editor run offers its advertised tools in any mode, and a live run offers
/// only its working mode's list — so in live annotate, say, `canvas.picture`
/// is bound but refused. `erase` goes through `revise`.
pub fn script_allowed_tools(profile: Profile, mode: Mode) -> Vec<&'static str> {
    engine_tool_names()
        .into_iter()
        .filter(|name| {
            // The validation toolkit reads or checks the run's own draft, and what it changes goes
            // through the ordinary tool calls (which keep their mode gates), so it is offered in
            // every profile and mode.
            if is_script_function(name) {
                return true;
            }
            if *name == "erase" {
                return match profile {
                    Profile::Headless => true,
                    Profile::Editor => {
                        find("revise").is_some_and(|e| advertised(e, Profile::Editor))
                    }
                    Profile::Live => mode_names(mode).contains(&"revise"),
                };
            }
            match profile {
                Profile::Headless => true,
                Profile::Editor => find(name).is_some_and(|e| advertised(e, Profile::Editor)),
                Profile::Live => mode_names(mode).contains(name),
            }
        })
        .collect()
}

/// The capability discovery `get_state` reports: the build version, the
/// effective profile and compact state, the advertised tool-list
/// fingerprints, the scripting surface (enabled, effective engine, runtime,
/// persistence and limits) and the drawing limits a client needs to plan
/// calls. Everything here is read from the registry and the script limits,
/// never restated.
///
/// Scripting availability is reported for the process that would execute a
/// run, with the gates named rather than folded into one claim:
///
/// - `script.gateway_enabled` is the front door's gate: the headless
///   service for a headless run, this process's own server for an editor
///   run, and `null` (unknown here) for a live run seen from inside its
///   window — a headless gateway that forwards the call fills it in (see
///   [`overlay_live_gateway`]).
/// - `script.window_enabled` is the executing window's gate
///   (`scoped_script::enabled`): a bool for a live run, `null` when the
///   executor is not a separate window.
/// - `script.enabled` (and its alias `script.usable`) is the end-to-end
///   answer for this connection: both gates where there are two, the one
///   gate where there is one. `script.blocked_by` names the gate that
///   refuses, when one does. `engine` and `runtime` always describe the
///   executor process, so a gateway-blocked live run still reports the
///   window's engine while `usable` stays false.
pub fn capabilities(profile: Profile, mode: Mode) -> Value {
    let profile_name = match profile {
        Profile::Headless => "headless",
        Profile::Editor => "editor",
        Profile::Live => "live",
    };
    // The gates, for the process this answer is generated in. A headless run
    // executes in the service process; an editor or live run executes
    // through the scoped runner in this (window/editor) process, whose agent
    // gate is scoped_script::agent_enabled (on by default, explicit off to
    // disable) — the same gate script_listed uses, so capabilities and the
    // advertised tool list agree.
    let (gateway_enabled, window_enabled, executor, executor_on): (
        Option<bool>,
        Option<bool>,
        &'static str,
        bool,
    ) = match profile {
        Profile::Headless => {
            let on = super::script::enabled();
            (Some(on), None, "service", on)
        }
        Profile::Editor => {
            let on = super::scoped_script::agent_enabled();
            (Some(on), None, "editor", on)
        }
        Profile::Live => {
            let on = super::scoped_script::agent_enabled();
            (None, Some(on), "window", on)
        }
    };
    let usable = match (gateway_enabled, window_enabled) {
        (Some(g), None) => g,
        (None, Some(w)) => w,
        (Some(g), Some(w)) => g && w,
        (None, None) => false,
    };
    let blocked_by: Option<&'static str> = if usable {
        None
    } else {
        Some(match profile {
            Profile::Headless => "gateway",
            Profile::Editor => "editor",
            Profile::Live => "window",
        })
    };
    let engine = if executor_on {
        super::script::effective_engine()
    } else {
        "none"
    };
    let runtime = if engine == "ts" {
        super::script_ts::runtime()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
    } else {
        None
    };
    let timing = super::script_ts::Timing::standard();
    // Names and hashes come from the cached list facts: the fingerprint must
    // stay a digest of the real `tools/list` payload, with no detour through
    // capabilities (which would recurse), and a polling client must not make
    // every `get_state` rebuild and rehash the whole tool surface.
    let facts = list_facts(profile);
    json!({
        "version": crate::version::VERSION,
        "profile": profile_name,
        "connection_profile": profile_name,
        "mode": mode.name(),
        "mcp": {
            "profile": mcp_profile(profile),
            "compact_requested": compact_requested(),
            "fingerprint": facts.advertised_hash,
            "full_fingerprint": facts.full_hash,
            "tools": facts.advertised_names,
        },
        "script": {
            "enabled": usable,
            "usable": usable,
            "gateway_enabled": gateway_enabled,
            "window_enabled": window_enabled,
            "blocked_by": blocked_by,
            "executor": executor,
            "api_version": super::script::SCRIPT_API_VERSION,
            "engine": engine,
            "runtime": runtime,
            "persistent": engine == "ts",
            "session_lifetime": session_lifetime(profile, engine),
            "tools": script_names(),
            "bound_tools": engine_tool_names(),
            "allowed_tools": script_allowed_tools(profile, mode),
            "extras": SCRIPT_EXTRAS,
            // crtalo.<name>(args): the service functions, and the run scopes they are offered in.
            "services": service_names(),
            "functions": script_functions(),
        },
        "persistence": {
            "kind": match profile {
                Profile::Headless => "file",
                Profile::Editor => "draft",
                Profile::Live => "window",
            },
            "locking": "per-drawing",
            "revision_checked": true,
        },
        "limits": {
            "script_calls": super::script::MAX_CALLS,
            "script_seconds": timing.timeout_ms / 1000,
            "script_source_chars": super::script::MAX_SOURCE,
            "script_library_chars": super::script::MAX_LIBRARY,
            "script_memory_bytes": super::script::MAX_MEMORY_BYTES,
            "script_pictures": super::script::MAX_PICTURES,
            "get_state_page_bytes": super::query::PAGE_BYTES,
            "get_state_page_limit": 1000,
        },
    })
}

/// The `mcp.profile` a capabilities answer names: the surface, with the compact fallback applied.
fn mcp_profile(profile: Profile) -> &'static str {
    match surface() {
        Surface::Script => "script",
        _ if compact_effective(profile) => "compact",
        _ => "full",
    }
}

/// Every JavaScript function a program has, by its namespace, derived from the registry: `canvas`
/// (the bound tools and shorthands), `layout` (the geometry helpers) and `crtalo` (the services).
pub fn script_functions() -> Value {
    let mut layout = vec!["row", "column", "grid", "center"];
    layout.extend(super::script_layout::NAMES.iter().copied());
    let mut canvas = script_names();
    canvas.extend(SCRIPT_EXTRAS.iter().copied());
    canvas.extend(function_names());
    json!({
        "canvas": canvas,
        "layout": layout,
        "crtalo": service_names(),
    })
}

/// Applies the headless gateway's half of a live drawing's capabilities to a
/// capabilities object the window generated for its own live draft.
///
/// `get_state` on a live drawing is delegated to the window, so the window
/// can only report its own gate (`script.window_enabled`); the gateway is
/// the other gate — it refuses a `script` call before delegating while
/// scripting is off in the service process. This overlay fills in
/// `script.gateway_enabled` from the gateway process, recomputes the
/// end-to-end `enabled`/`usable` (both gates) and `blocked_by`, and replaces
/// `mcp` with the list this client was actually advertised by the gateway
/// (compact or full, gateway scripting gate), keeping `profile` as the
/// draft's (`live`) and recording `connection_profile: "headless"`.
/// `engine`, `runtime` and `session_lifetime` are left as the window
/// computed them: the window is the executor, in whichever engine it would
/// run. A missing/non-bool `window_enabled` is treated as off, never as on.
pub fn overlay_live_gateway(caps: &mut Value, gateway_enabled: bool) {
    let window_enabled = caps["script"]["window_enabled"].as_bool().unwrap_or(false);
    let usable = gateway_enabled && window_enabled;
    let facts = list_facts(Profile::Headless);
    caps["connection_profile"] = json!("headless");
    caps["mcp"] = json!({
        "profile": mcp_profile(Profile::Headless),
        "compact_requested": compact_requested(),
        "fingerprint": facts.advertised_hash,
        "full_fingerprint": facts.full_hash,
        "tools": facts.advertised_names,
    });
    let Some(script) = caps["script"].as_object_mut() else {
        return;
    };
    script.insert("gateway_enabled".into(), json!(gateway_enabled));
    script.insert("window_enabled".into(), json!(window_enabled));
    script.insert("enabled".into(), json!(usable));
    script.insert("usable".into(), json!(usable));
    script.insert(
        "blocked_by".into(),
        if !gateway_enabled {
            json!("gateway")
        } else if !window_enabled {
            json!("window")
        } else {
            Value::Null
        },
    );
}

/// Applies [`overlay_live_gateway`] to a live `get_state` MCP answer: the
/// capabilities object inside the first text content item. Only that text
/// is rewritten; pictures, error shape and every other field pass through
/// untouched, and an error answer (or one whose text is not a JSON object
/// with capabilities) is returned unchanged.
pub fn overlay_live_gateway_answer(answer: Value, gateway_enabled: bool) -> Value {
    if answer.get("isError").and_then(Value::as_bool) == Some(true) {
        return answer;
    }
    let mut answer = answer;
    let Some(content) = answer.get_mut("content").and_then(Value::as_array_mut) else {
        return answer;
    };
    for item in content.iter_mut() {
        if item.get("type").and_then(Value::as_str) != Some("text") {
            continue;
        }
        let Some(text) = item.get("text").and_then(Value::as_str) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_str::<Value>(text) else {
            return answer;
        };
        if value.get("capabilities").is_none_or(|c| !c.is_object()) {
            return answer;
        }
        overlay_live_gateway(&mut value["capabilities"], gateway_enabled);
        item["text"] = json!(value.to_string());
        return answer;
    }
    answer
}

/// The generated reference tables: one row per registered tool (profiles,
/// revision contract, script binding, compact membership) and the script
/// bindings. `docs/features/registry.md` carries this table, and a test
/// holds the two together.
pub fn reference_markdown() -> String {
    let mut out = String::from(
        "| Tool | Profiles | Revision (headless) | Script | Compact |\n|---|---|---|---|---|\n",
    );
    for entry in ENTRIES {
        let profiles: Vec<&str> = entry
            .profiles
            .iter()
            .map(|p| match p {
                Profile::Headless => "headless",
                Profile::Editor => "editor",
                Profile::Live => "live",
            })
            .collect();
        let revision = match entry.revision {
            Revision::Own => "own",
            Revision::ReadOnly => "id",
            Revision::Edit => "id + revision",
            Revision::EditOptional => "id, revision optional",
        };
        let script = match entry.script {
            ScriptBinding::Tool => "canvas tool",
            ScriptBinding::NotScriptable => "-",
        };
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} |\n",
            entry.name,
            profiles.join(", "),
            revision,
            script,
            if entry.compact { "yes" } else { "-" },
        ));
    }
    out.push_str("\nScript extras (not MCP tools): ");
    out.push_str(
        &SCRIPT_EXTRAS
            .iter()
            .map(|e| format!("`canvas.{e}`"))
            .collect::<Vec<_>>()
            .join(", "),
    );
    out.push('\n');
    out
}

/// The full reference answer for the `tool_reference` discovery tool: the
/// complete tool definitions (nested schemas included) for the headless
/// server, optionally narrowed to `names`, plus the registry tables. Built
/// from the registry at call time, so it can never lag the advertised list.
pub fn reference(names: &[&str], markdown: bool) -> Result<Value, String> {
    let all = full_tools(Profile::Headless, true);
    let known: Vec<&str> = all.iter().filter_map(|t| t["name"].as_str()).collect();
    for name in names {
        if !known.contains(name) {
            return Err(format!(
                "no tool named {name:?}. Available: {}",
                known.join(", ")
            ));
        }
    }
    let tools: Vec<Value> = all
        .into_iter()
        .filter(|t| names.is_empty() || names.contains(&t["name"].as_str().unwrap_or("")))
        .collect();
    // `tools` is the complete reference (the script definition is included
    // even while scripting is off, so it is readable before enabling it);
    // the two fingerprints name the lists a client can compare against:
    // `fingerprint` is the actually advertised list (the same value as
    // capabilities' `mcp.fingerprint` for this connection), and
    // `full_fingerprint` the full non-compact advertised list.
    let mut answer = json!({
        "profile": if compact_effective(Profile::Headless) { "compact" } else { "full" },
        "fingerprint": fingerprint(Profile::Headless),
        "full_fingerprint": full_fingerprint(Profile::Headless),
        "reference_scope": "complete",
        "script_listed": super::script::enabled(),
        "tools": tools,
        "script": {
            "api_version": super::script::SCRIPT_API_VERSION,
            "tools": script_names(),
            "extras": SCRIPT_EXTRAS,
            "functions": script_functions(),
        },
    });
    if markdown {
        answer["reference"] = json!(reference_markdown());
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::Mode as M;

    #[test]
    fn names_are_unique_and_builders_match_their_entries() {
        let mut seen: Vec<&str> = Vec::new();
        for entry in ENTRIES {
            assert!(
                !seen.contains(&entry.name),
                "{} registered twice",
                entry.name
            );
            seen.push(entry.name);
            let def = (entry.schema)(Profile::Headless);
            assert_eq!(
                def.name, entry.name,
                "builder for {} returns {}",
                entry.name, def.name
            );
        }
    }

    #[test]
    fn every_advertised_tool_has_a_route() {
        for entry in ENTRIES {
            if advertised(entry, Profile::Headless) {
                assert_ne!(
                    entry.headless,
                    HeadlessRoute::None,
                    "{} advertised headless but unrouted",
                    entry.name
                );
            }
            if advertised(entry, Profile::Editor) || advertised(entry, Profile::Live) {
                assert!(
                    entry.draft.is_some(),
                    "{} advertised editor/live but has no draft handler",
                    entry.name
                );
            }
        }
    }

    #[test]
    fn mode_and_editor_lists_are_the_registered_ones() {
        // The editor agent's tools are exactly the editor-advertised non-legacy entries.
        for name in editor_names() {
            let entry = find(name).unwrap();
            assert!(
                advertised(entry, Profile::Editor) && !entry.legacy,
                "{name}"
            );
        }
        assert!(editor_names().contains(&"read_skill") && editor_names().contains(&"set_mode"));
        assert!(!editor_names().contains(&"canvas_get_state"));
        // The tools added after the first registry draft are editor tools too.
        for name in ["inspect", "auto_layout", "components", "script"] {
            assert!(editor_names().contains(&name), "editor tools lack {name}");
        }
        assert!(!editor_names().contains(&"apply_preview"));
        // Live mode lists: picture is draw-only, scenes never in annotate.
        assert!(mode_names(M::Draw).contains(&"picture"));
        assert!(!mode_names(M::Annotate).contains(&"picture"));
        assert!(!mode_names(M::Annotate).contains(&"scenes"));
        assert!(mode_names(M::Diagram).contains(&"layout_align"));
        assert!(!mode_names(M::Draw).contains(&"read_skill"));
        // Pins and callouts are never tidy-mode tools; components never annotate's.
        assert!(!mode_names(M::Tidy).contains(&"pins"));
        assert!(!mode_names(M::Tidy).contains(&"callouts"));
        assert!(mode_names(M::Annotate).contains(&"pins"));
        assert!(!mode_names(M::Annotate).contains(&"components"));
        assert!(mode_names(M::Tidy).contains(&"auto_layout"));
        assert!(!mode_names(M::Draw).contains(&"auto_layout"));
    }

    #[test]
    fn script_bindings_are_the_registered_draft_tools() {
        let names = script_names();
        for expected in [
            "draw",
            "fill",
            "letter",
            "shapes",
            "revise",
            "place",
            "pins",
            "scenes",
            "callouts",
            "layout_align",
            "tidy",
            "diagram",
            "picture",
            "edit_content",
            "timeline_edit",
            "chart_edit",
            "components",
            "auto_layout",
            "get_state",
            "look",
            "inspect",
            "stamps",
        ] {
            assert!(names.contains(&expected), "canvas.{expected} missing");
        }
        // finish, set_mode and generate_image are drawing actions a script calls (the editor
        // agent's terminal step, mode and picture); the rest are not canvas.* functions.
        for name in ["finish", "set_mode", "generate_image", "get_state"] {
            assert!(names.contains(&name), "canvas.{name} must be scriptable");
        }
        for excluded in [
            "canvas_open",
            "export",
            "script",
            "read_skill",
            "apply_preview",
            "tool_reference",
            "stamp_add",
        ] {
            assert!(
                !names.contains(&excluded),
                "canvas.{excluded} must not be scriptable"
            );
        }
        assert!(script_callable("erase") && script_callable("query"));
    }

    #[test]
    fn compact_covers_every_headless_tool_directly_or_through_script() {
        // The compact profile offers the session/job tools directly (they have
        // no canvas.<tool> form) plus discovery, and every drawing tool it
        // does not list directly stays reachable as canvas.<tool> in script:
        // no headless functionality is stranded by the compact list.
        let compact: Vec<&str> = ENTRIES
            .iter()
            .filter(|e| e.compact)
            .map(|e| e.name)
            .collect();
        assert_eq!(
            compact,
            [
                "canvas_open",
                "import_copy",
                "get_state",
                "look",
                "stamps",
                "inspect",
                "finish",
                "export",
                "wait",
                "list",
                "open_in_editor",
                "apply_preview",
                "create_drawing",
                "get_drawing",
                "script",
            ]
        );
        for entry in ENTRIES.iter().filter(|e| advertised(e, Profile::Headless)) {
            // stamp_add is the known exception: it is neither compact nor scriptable, so a
            // compact-profile client cannot reach it yet. Making it compact changes the pinned
            // 16-tool list; making it scriptable rebuilds the TypeScript engine bundle.
            // A tool a service function answers (crtalo.<name>, SERVICE_FUNCTIONS) is reached through
            // `script`, which every compact client has: stamp_add is one, and so is workspace.
            let through_service = SERVICE_FUNCTIONS.iter().any(|f| f.tool == entry.name);
            assert!(
                entry.compact
                    || script_names().contains(&entry.name)
                    || entry.name == "stamp_add"
                    || through_service,
                "{} is neither compact nor scriptable: compact clients cannot reach it",
                entry.name
            );
        }
    }

    #[test]
    fn compact_falls_back_to_full_without_scripting() {
        super::super::script::force_enabled(Some(false));
        force_compact(Some(true));
        assert!(!compact_effective(Profile::Headless));
        let names: Vec<String> = tools(Profile::Headless)
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert!(
            names.contains(&"draw".to_owned()),
            "full fallback advertises draw"
        );
        assert!(!names.contains(&"tool_reference".to_owned()));
        force_compact(None);
        super::super::script::force_enabled(None);
    }

    #[test]
    fn compact_advertises_only_its_surface_and_changes_the_advertised_fingerprint() {
        super::super::script::force_enabled(Some(true));
        force_compact(Some(true));
        let names: Vec<String> = tools(Profile::Headless)
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names.len(), 15, "{names:?}");
        assert!(!names.contains(&"tool_reference".to_owned()), "{names:?}");
        for expected in [
            "canvas_open",
            "import_copy",
            "get_state",
            "script",
            "look",
            "stamps",
            "inspect",
            "finish",
            "export",
            "wait",
            "list",
            "open_in_editor",
            "apply_preview",
            "create_drawing",
            "get_drawing",
        ] {
            assert!(names.contains(&expected.to_owned()), "{expected}");
        }
        // The advertised fingerprint follows the compact selection (a cached
        // full list must not survive the switch), while the full fingerprint
        // stays stable across it.
        let compact_fp = fingerprint(Profile::Headless);
        let compact_full = full_fingerprint(Profile::Headless);
        assert_ne!(compact_fp, compact_full);
        force_compact(Some(false));
        assert_ne!(compact_fp, fingerprint(Profile::Headless));
        assert_eq!(compact_full, full_fingerprint(Profile::Headless));
        assert_eq!(compact_fp.len(), 64);
        force_compact(None);
        super::super::script::force_enabled(None);
    }

    #[test]
    fn reference_includes_nested_schemas_for_every_tool() {
        let answer = reference(&[], false).unwrap();
        let tools = answer["tools"].as_array().unwrap();
        assert!(tools.len() >= 29, "{} tools", tools.len());
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            assert!(
                tool["inputSchema"]["properties"].is_object(),
                "{name} has no nested schema"
            );
        }
        let one = reference(&["draw"], true).unwrap();
        assert_eq!(one["tools"].as_array().unwrap().len(), 1);
        assert!(one["reference"].as_str().unwrap().contains("| `draw` |"));
        assert!(reference(&["nope"], false).is_err());
    }

    #[test]
    fn reference_markdown_lists_every_entry() {
        let md = reference_markdown();
        for entry in ENTRIES {
            assert!(
                md.contains(&format!("| `{}` |", entry.name)),
                "reference lacks {}",
                entry.name
            );
        }
    }

    #[test]
    fn the_documented_table_matches_the_generated_one() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/features/registry.md");
        let doc = std::fs::read_to_string(&path).expect("docs/features/registry.md");
        for line in reference_markdown().lines() {
            if line.starts_with("| `") {
                assert!(doc.contains(line), "registry.md table drifted at: {line}");
            }
        }
    }

    #[test]
    fn capabilities_report_version_profile_engine_limits_and_fingerprint() {
        super::super::script::force_enabled(Some(true));
        let caps = capabilities(Profile::Headless, M::Draw);
        assert_eq!(caps["version"], crate::version::VERSION);
        assert_eq!(caps["profile"], "headless");
        assert_eq!(caps["mcp"]["profile"], "full");
        assert_eq!(caps["mcp"]["fingerprint"].as_str().unwrap().len(), 64);
        assert_eq!(
            caps["script"]["api_version"].as_u64(),
            Some(u64::from(super::super::script::SCRIPT_API_VERSION))
        );
        assert!(caps["script"]["enabled"].as_bool().unwrap());
        assert_eq!(caps["script"]["gateway_enabled"], true);
        assert!(caps["script"]["window_enabled"].is_null());
        assert!(caps["script"]["blocked_by"].is_null());
        assert_eq!(caps["mcp"]["full_fingerprint"].as_str().unwrap().len(), 64);
        assert_eq!(
            caps["limits"]["script_calls"].as_u64(),
            Some(super::super::script::MAX_CALLS as u64)
        );
        assert_eq!(
            caps["limits"]["get_state_page_bytes"].as_u64(),
            Some(super::super::query::PAGE_BYTES as u64)
        );
        assert!(
            caps["mcp"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t == "draw")
        );
        super::super::script::force_enabled(None);
        // Editor scripting is the scoped runner's gate in this process;
        // drive both forces (under the scoped lock) so the answer does not
        // depend on the ambient environment or a parallel test.
        let _guard = super::super::scoped_script::test_lock();
        super::super::scoped_script::force_scoped_on(Some(false));
        super::super::script::force_enabled(Some(false));
        let off = capabilities(Profile::Editor, M::Draw);
        assert_eq!(off["script"]["enabled"], false);
        assert_eq!(off["script"]["engine"], "none");
        assert_eq!(off["script"]["executor"], "editor");
        assert_eq!(off["persistence"]["kind"], "draft");
        super::super::scoped_script::force_scoped_on(Some(true));
        super::super::script::force_enabled(Some(true));
        let on = capabilities(Profile::Editor, M::Draw);
        assert_eq!(on["script"]["enabled"], true);
        assert_eq!(on["script"]["gateway_enabled"], true);
        assert_ne!(on["script"]["engine"], "none");
        super::super::scoped_script::force_scoped_on(None);
        super::super::script::force_enabled(None);
    }

    #[test]
    fn typescript_default_script_list_matches_the_registry() {
        // protocol.ts keeps a fallback list for runs sent without one; it must
        // be the registry's list (the run itself carries the registry list).
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("script-engine/src/protocol.ts");
        let text = std::fs::read_to_string(&path).expect("protocol.ts");
        let start = text
            .find("export const TOOLS")
            .expect("TOOLS in protocol.ts");
        let end = text[start..].find("] as const").expect("TOOLS list end") + start;
        let list = &text[start..end];
        let mut listed: Vec<String> = Vec::new();
        for line in list.lines() {
            let code = line.split("//").next().unwrap_or("");
            for token in code.split('"').skip(1).step_by(2) {
                listed.push(token.to_owned());
            }
        }
        // The fallback is the list a run carries: the tools, erase and the validation toolkit's
        // flat functions (engine_tool_names is what Crtalo sends with every run).
        let mut wanted = engine_tool_names();
        listed.sort();
        wanted.sort();
        assert_eq!(
            listed, wanted,
            "protocol.ts TOOLS drifted from the registry"
        );
    }

    #[test]
    fn typescript_default_service_list_matches_the_registry() {
        // protocol.ts keeps a SERVICES fallback for runs sent without a services list; it must
        // be the registry's service names (the run itself carries them).
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("script-engine/src/protocol.ts");
        let text = std::fs::read_to_string(&path).expect("protocol.ts");
        let start = text
            .find("export const SERVICES")
            .expect("SERVICES in protocol.ts");
        let end = text[start..].find("] as const").expect("SERVICES list end") + start;
        let list = &text[start..end];
        let mut listed: Vec<String> = list
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect();
        let mut wanted: Vec<String> = service_names().iter().map(|n| n.to_string()).collect();
        listed.sort();
        wanted.sort();
        assert_eq!(
            listed, wanted,
            "protocol.ts SERVICES drifted from the registry"
        );
    }

    #[test]
    fn every_service_function_is_answered_by_a_registered_tool() {
        for function in SERVICE_FUNCTIONS {
            assert!(
                find(function.tool).is_some(),
                "crtalo.{} names {} which is not registered",
                function.js,
                function.tool
            );
        }
        // A tool may serve several functions (apply_preview serves two), never the same name twice.
        let names = service_names();
        for (index, name) in names.iter().enumerate() {
            assert!(!names[..index].contains(name), "{name} twice");
        }
    }

    #[test]
    fn the_script_only_surface_refuses_every_direct_name_but_script() {
        force_surface(Some(Surface::Script));
        assert!(direct_refusal("script").is_none());
        for name in [
            "draw",
            "canvas_open",
            "get_drawing",
            "tool_reference",
            "canvas_apply_patch",
        ] {
            let message = direct_refusal(name).unwrap_or_else(|| panic!("{name} allowed"));
            assert!(message.starts_with("Crtalo is script-only"), "{message}");
        }
        let open = direct_refusal("canvas_open").unwrap();
        assert!(open.contains("crtalo.open(args)"), "{open}");
        let draw = direct_refusal("draw").unwrap();
        assert!(draw.contains("canvas.draw(args)"), "{draw}");
        force_surface(None);
        assert!(
            direct_refusal("draw").is_none(),
            "the full test surface offers direct tools"
        );
    }
}
