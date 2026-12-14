//! Parameterized PsychoScript recipe library: named, editable templates that insert
//! professional diagrams, slides, dashboards, tables, charts and timelines into a
//! drawing in one script run.
//!
//! A recipe is data, not code on disk that runs by itself: loading and listing a
//! recipe never executes its template. Only the explicit insert call
//! (insert_recipe) runs generated code, and that code is built here by injecting
//! validated parameters as a JSON object named P (plus the placement under the
//! keys _at and _prefix). Parameter values are never interpolated into the code
//! as raw text, so a title containing quotes or a newline cannot break out of
//! its string. Templates may also use double-brace placeholders; each is
//! replaced by the JSON literal of the validated value, never by raw text.
//!
//! Built-in recipes bundle their template (recipes/<id>.js) and a preview
//! thumbnail (recipes/thumbs/<id>.svg) inside the binary. User recipes live as
//! JSON files in the recipes folder of the app data directory and follow the
//! same contract; see docs/features/recipes.md for the format and for the exact
//! editor hooks a later change should wire up. Nothing here runs on startup:
//! the only reach from main.rs is the recipes subcommand and this module.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

mod cli;
pub mod program;
#[cfg(test)]
pub(super) mod tests;

pub use cli::run_cli;

/// The longest template source a recipe may hold, in characters.
pub const MAX_TEMPLATE_CHARS: usize = 100_000;
/// The longest user recipe file read from disk, in bytes.
pub const MAX_USER_FILE_BYTES: u64 = 512 * 1024;
/// The longest thumbnail SVG a recipe may carry, in bytes.
pub const MAX_THUMBNAIL_BYTES: usize = 64 * 1024;
/// The format tag of a user recipe file.
pub const USER_FORMAT: &str = "crtalo-recipe/1";
const MAX_PARAMS: usize = 24;
const MAX_FIELDS: usize = 12;
const MAX_DESCRIPTION: usize = 500;
const MAX_TITLE: usize = 80;

// ---------------------------------------------------------------------------
// Recipe model
// ---------------------------------------------------------------------------

/// Where a parameter value comes from in a form: its editing kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    /// One line of text.
    Text,
    /// Multi-line text.
    Textarea,
    /// A finite number.
    Number,
    /// A whole number.
    Integer,
    /// True or false.
    Boolean,
    /// One of a fixed list of words.
    Select,
    /// A "#rrggbb" colour.
    Color,
    /// A list of one-line strings.
    StringList,
    /// A list of objects, each with its own fields.
    ObjectList,
    /// CSV text with a header row.
    Csv,
}

impl ParamKind {
    pub fn name(self) -> &'static str {
        match self {
            ParamKind::Text => "text",
            ParamKind::Textarea => "textarea",
            ParamKind::Number => "number",
            ParamKind::Integer => "integer",
            ParamKind::Boolean => "boolean",
            ParamKind::Select => "select",
            ParamKind::Color => "color",
            ParamKind::StringList => "string_list",
            ParamKind::ObjectList => "object_list",
            ParamKind::Csv => "csv",
        }
    }

    fn is_scalar(self) -> bool {
        !matches!(
            self,
            ParamKind::StringList | ParamKind::ObjectList | ParamKind::Csv
        )
    }
}

/// One field of an object-list parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    pub name: String,
    #[serde(default)]
    pub label: String,
    pub kind: ParamKind,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub default: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// One editable parameter of a recipe: its name in P, its form label, its kind,
/// the default used when the caller omits it, and its bounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamDef {
    pub name: String,
    #[serde(default)]
    pub label: String,
    pub kind: ParamKind,
    #[serde(default)]
    pub default: Value,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub help: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Longest text (characters) for text kinds; longest item for lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<usize>,
    /// Most items for list kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<usize>,
    /// The fields of an object-list parameter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub item_fields: Vec<FieldDef>,
}

fn yes() -> bool {
    true
}

/// Whether a recipe ships with the app or was saved by the person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipeSource {
    #[default]
    Builtin,
    User,
}

impl RecipeSource {
    pub fn name(self) -> &'static str {
        match self {
            RecipeSource::Builtin => "builtin",
            RecipeSource::User => "user",
        }
    }
}

/// A recipe ready to list, preview and resolve. The template is PsychoScript
/// (JavaScript) body code that reads P; it is never run until insert_recipe.
/// A script recipe (`program`, see program.rs) is instead a whole program that
/// reads its parameters from the global `params`, and has no placeholders.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeDefinition {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub source: RecipeSource,
    pub params: Vec<ParamDef>,
    pub template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_svg: Option<String>,
    /// True for a script recipe saved by crtalo.recipes.save: the template is the program itself.
    #[serde(default, skip_serializing_if = "is_false")]
    pub program: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl RecipeDefinition {
    /// The parameter object a form starts from: every parameter at its default.
    pub fn defaults(&self) -> Value {
        defaults(self)
    }

    /// The listing row for a picker: identity, source, and whether a preview
    /// thumbnail exists, without the template body.
    pub fn summary(&self) -> RecipeSummary {
        RecipeSummary {
            id: self.id.clone(),
            title: self.title.clone(),
            category: self.category.clone(),
            description: self.description.clone(),
            source: self.source,
            has_thumbnail: self
                .thumbnail_svg
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty()),
            params: self.params.iter().map(|p| p.name.clone()).collect(),
        }
    }
}

/// One row of a recipe picker.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecipeSummary {
    pub id: String,
    pub title: String,
    pub category: String,
    pub description: String,
    pub source: RecipeSource,
    pub has_thumbnail: bool,
    pub params: Vec<String>,
}

/// Where resolved code puts the recipe, and the id prefix it derives its
/// element ids from. The template uniquifies the prefix against the ids
/// already on the canvas, so inserting twice never collides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// Top-left corner in world units.
    pub at: [f64; 2],
    /// Element id prefix, or None for the recipe's own default prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

impl Placement {
    pub fn at(x: f64, y: f64) -> Self {
        Self {
            at: [x, y],
            prefix: None,
        }
    }
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            at: [0.0, 0.0],
            prefix: None,
        }
    }
}

/// Why a recipe call was refused. Invalid carries one message per problem,
/// shaped like the parameter they belong to ("metrics[1].value: ...").
#[derive(Clone, Debug, PartialEq)]
pub enum RecipeError {
    NotFound(String),
    Invalid(Vec<String>),
    Storage(String),
    Template(String),
}

impl RecipeError {
    fn invalid(message: impl Into<String>) -> Self {
        RecipeError::Invalid(vec![message.into()])
    }
}

impl fmt::Display for RecipeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecipeError::NotFound(id) => write!(f, "no recipe named {id}"),
            RecipeError::Invalid(list) => write!(f, "{}", list.join("; ")),
            RecipeError::Storage(message) => write!(f, "{message}"),
            RecipeError::Template(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for RecipeError {}

/// What one insert_recipe run did, for the editor to report and undo around.
#[derive(Clone, Debug)]
pub struct RecipeRun {
    /// The generated PsychoScript that ran (kept for preview and debugging).
    pub code: String,
    /// Element ids the run added, in document order. Empty on failure: a
    /// failed run rolls the draft back whole.
    pub added_ids: Vec<String>,
    /// The draft revision after the run.
    pub revision: u64,
    pub ok: bool,
    /// The engine that ran the code ("ts" or "rust").
    pub engine: String,
    /// The failure message when the run did not succeed.
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Built-in catalog
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn field(
    name: &str,
    label: &str,
    kind: ParamKind,
    required: bool,
    default: Value,
    options: &[&str],
    min: Option<f64>,
    max: Option<f64>,
) -> FieldDef {
    FieldDef {
        name: name.into(),
        label: if label.is_empty() {
            name.into()
        } else {
            label.into()
        },
        kind,
        required,
        default,
        options: options.iter().map(|s| s.to_string()).collect(),
        min,
        max,
    }
}

fn ftext(name: &str, label: &str, required: bool, default: &str) -> FieldDef {
    field(
        name,
        label,
        ParamKind::Text,
        required,
        json!(default),
        &[],
        None,
        None,
    )
}

fn fcolor(name: &str, label: &str, default: &str) -> FieldDef {
    field(
        name,
        label,
        ParamKind::Color,
        false,
        json!(default),
        &[],
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn param(
    name: &str,
    label: &str,
    kind: ParamKind,
    default: Value,
    required: bool,
    help: &str,
    options: &[&str],
    min: Option<f64>,
    max: Option<f64>,
    max_items: Option<usize>,
    item_fields: Vec<FieldDef>,
) -> ParamDef {
    ParamDef {
        name: name.into(),
        label: if label.is_empty() {
            name.into()
        } else {
            label.into()
        },
        kind,
        default,
        required,
        help: help.into(),
        options: options.iter().map(|s| s.to_string()).collect(),
        min,
        max,
        max_length: None,
        max_items,
        item_fields,
    }
}

fn text(name: &str, label: &str, default: &str) -> ParamDef {
    param(
        name,
        label,
        ParamKind::Text,
        json!(default),
        true,
        "",
        &[],
        None,
        None,
        None,
        Vec::new(),
    )
}

fn opt_text(name: &str, label: &str, default: &str, help: &str) -> ParamDef {
    param(
        name,
        label,
        ParamKind::Text,
        json!(default),
        false,
        help,
        &[],
        None,
        None,
        None,
        Vec::new(),
    )
}

fn textarea(name: &str, label: &str, default: &str) -> ParamDef {
    param(
        name,
        label,
        ParamKind::Textarea,
        json!(default),
        true,
        "",
        &[],
        None,
        None,
        None,
        Vec::new(),
    )
}

fn strings(items: &[&str]) -> Value {
    json!(items.iter().collect::<Vec<_>>())
}

fn string_list(name: &str, label: &str, default: &[&str], max_items: usize) -> ParamDef {
    param(
        name,
        label,
        ParamKind::StringList,
        strings(default),
        true,
        "",
        &[],
        None,
        None,
        Some(max_items),
        Vec::new(),
    )
}

fn builtin(
    id: &str,
    title: &str,
    category: &str,
    description: &str,
    params: Vec<ParamDef>,
    template: &'static str,
    thumbnail: &'static str,
) -> RecipeDefinition {
    RecipeDefinition {
        id: id.into(),
        title: title.into(),
        category: category.into(),
        description: description.into(),
        source: RecipeSource::Builtin,
        params,
        template: template.into(),
        thumbnail_svg: Some(thumbnail.into()),
        program: false,
    }
}

/// The eleven built-in recipes, in picker order.
pub fn builtin_recipes() -> Vec<RecipeDefinition> {
    vec![
        builtin(
            "three-tier-application",
            "Three-tier application",
            "Architecture",
            "Client, presentation, application and data tiers with the request path labelled, plus an optional cache.",
            vec![
                text("title", "Title", "Three-tier application"),
                text("client_label", "Client box", "Client"),
                text(
                    "frontend_label",
                    "Presentation tier",
                    "Presentation - Web UI",
                ),
                text(
                    "backend_label",
                    "Application tier",
                    "Application - API service",
                ),
                text("database_label", "Data tier", "Data - Database"),
                param(
                    "database_kind",
                    "Data tier shape",
                    ParamKind::Select,
                    json!("database"),
                    true,
                    "",
                    &["database", "rect"],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
                text("client_link", "Client link label", "HTTPS"),
                text(
                    "frontend_link",
                    "Presentation to application label",
                    "JSON / RPC",
                ),
                text("backend_link", "Application to data label", "SQL"),
                param(
                    "show_cache",
                    "Show cache beside the application tier",
                    ParamKind::Boolean,
                    json!(true),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
                text("cache_label", "Cache label", "Cache"),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#1971c2"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/three-tier-application.js"),
            include_str!("../recipes/thumbs/three-tier-application.svg"),
        ),
        builtin(
            "event-driven-architecture",
            "Event-driven architecture",
            "Architecture",
            "Producers publish event types to a broker, which delivers them to consumers.",
            vec![
                text("title", "Title", "Event-driven architecture"),
                string_list(
                    "producers",
                    "Producers",
                    &["Order service", "Payment service"],
                    6,
                ),
                string_list(
                    "consumers",
                    "Consumers",
                    &["Inventory", "Billing", "Notifications"],
                    6,
                ),
                string_list(
                    "events",
                    "Event types",
                    &["order.created", "payment.completed"],
                    12,
                ),
                text("broker_label", "Broker label", "Event broker"),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#0c8599"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/event-driven-architecture.js"),
            include_str!("../recipes/thumbs/event-driven-architecture.svg"),
        ),
        builtin(
            "salesforce-integration",
            "Salesforce integration",
            "Integration",
            "Salesforce org, middleware and an external system, with the org objects and an operations note.",
            vec![
                text("title", "Title", "Salesforce integration"),
                text("org_label", "Org label", "Salesforce org"),
                text(
                    "middleware_label",
                    "Middleware label",
                    "Middleware - integration layer",
                ),
                text("external_label", "External system label", "External system"),
                string_list(
                    "objects",
                    "Org objects",
                    &["Account", "Contact", "Opportunity"],
                    8,
                ),
                param(
                    "direction",
                    "Org to middleware direction",
                    ParamKind::Select,
                    json!("bidirectional"),
                    true,
                    "Bidirectional draws an arrowhead at both ends; inbound points into the org, outbound out of it.",
                    &["bidirectional", "inbound", "outbound"],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
                text("sync_label", "Sync arrow label", "Near real-time sync"),
                text("flow_label", "External flow label", "Requests / webhooks"),
                text("auth_label", "Authentication label", "OAuth 2.0"),
                textarea(
                    "note_label",
                    "Operations note",
                    "Dedupe and retry on failures; log every sync run.",
                ),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#1971c2"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/salesforce-integration.js"),
            include_str!("../recipes/thumbs/salesforce-integration.svg"),
        ),
        builtin(
            "deployment-diagram",
            "Deployment diagram",
            "Architecture",
            "The same services in two environment lanes, pulling from a registry, with a promote arrow.",
            vec![
                text("title", "Title", "Deployment diagram"),
                text("region_label", "Region line", "Region: eu-west-1"),
                opt_text("environment_left", "First environment", "Staging", ""),
                opt_text("environment_right", "Second environment", "Production", ""),
                string_list(
                    "services",
                    "Services per environment",
                    &["Web app", "API", "Worker"],
                    5,
                ),
                text("registry_label", "Registry label", "Container registry"),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#2f9e44"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/deployment-diagram.js"),
            include_str!("../recipes/thumbs/deployment-diagram.svg"),
        ),
        builtin(
            "slide-title",
            "Slide title",
            "Slides",
            "A title slide: accent bar, large title, subtitle and a presenter and date line.",
            vec![
                text("title", "Slide title", "Quarterly review"),
                text("subtitle", "Subtitle", "Results and outlook"),
                opt_text(
                    "presenter",
                    "Presenter",
                    "Ana Novak",
                    "Leave empty to show only the date.",
                ),
                opt_text("date_label", "Date line", "December 2026", ""),
                param(
                    "slide_w",
                    "Slide width",
                    ParamKind::Integer,
                    json!(960),
                    true,
                    "",
                    &[],
                    Some(480.0),
                    Some(2560.0),
                    None,
                    Vec::new(),
                ),
                param(
                    "slide_h",
                    "Slide height",
                    ParamKind::Integer,
                    json!(540),
                    true,
                    "",
                    &[],
                    Some(270.0),
                    Some(1440.0),
                    None,
                    Vec::new(),
                ),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#1971c2"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/slide-title.js"),
            include_str!("../recipes/thumbs/slide-title.svg"),
        ),
        builtin(
            "slide-comparison",
            "Slide comparison",
            "Slides",
            "Two options side by side with bulleted points and an optional verdict band.",
            vec![
                text("title", "Slide title", "Choose a direction"),
                text("left_title", "Left option", "Option A"),
                string_list(
                    "left_points",
                    "Left points",
                    &["Ships this quarter", "Lower cost", "Fewer features"],
                    6,
                ),
                text("right_title", "Right option", "Option B"),
                string_list(
                    "right_points",
                    "Right points",
                    &["Fuller release later", "Higher cost", "More features"],
                    6,
                ),
                opt_text(
                    "verdict",
                    "Verdict band",
                    "Verdict: start with A, revisit B next quarter",
                    "Leave empty for no verdict band.",
                ),
                param(
                    "slide_w",
                    "Slide width",
                    ParamKind::Integer,
                    json!(960),
                    true,
                    "",
                    &[],
                    Some(480.0),
                    Some(2560.0),
                    None,
                    Vec::new(),
                ),
                param(
                    "slide_h",
                    "Slide height",
                    ParamKind::Integer,
                    json!(540),
                    true,
                    "",
                    &[],
                    Some(270.0),
                    Some(1440.0),
                    None,
                    Vec::new(),
                ),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#1971c2"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/slide-comparison.js"),
            include_str!("../recipes/thumbs/slide-comparison.svg"),
        ),
        builtin(
            "metrics-dashboard",
            "Metrics dashboard",
            "Dashboards",
            "KPI cards over a chart of the same values, all in one unit.",
            vec![
                text("title", "Title", "Regional sales"),
                text("chart_title", "Chart title", "Sales by region (EUR k)"),
                param(
                    "chart_type",
                    "Chart type",
                    ParamKind::Select,
                    json!("bar"),
                    true,
                    "",
                    &["bar", "line", "area"],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
                param(
                    "metrics",
                    "Metrics",
                    ParamKind::ObjectList,
                    json!([
                        {"label": "North America", "value": 186, "unit": "k", "delta": "+12%", "colour": "#1971c2"},
                        {"label": "Europe", "value": 154, "unit": "k", "delta": "+8%", "colour": "#2f9e44"},
                        {"label": "Asia-Pacific", "value": 132, "unit": "k", "delta": "+15%", "colour": "#f08c00"},
                        {"label": "Latin America", "value": 98, "unit": "k", "delta": "-3%", "colour": "#6741d9"}
                    ]),
                    true,
                    "Each metric becomes one KPI card and one chart point. Every metric must use the same unit, because they share one chart axis: convert all values to a common unit (the defaults are EUR k by region) before adding them.",
                    &[],
                    None,
                    None,
                    Some(6),
                    vec![
                        ftext("label", "Label", true, ""),
                        field(
                            "value",
                            "Value",
                            ParamKind::Number,
                            true,
                            json!(0),
                            &[],
                            None,
                            None,
                        ),
                        ftext("unit", "Unit suffix", false, ""),
                        ftext("delta", "Delta", false, ""),
                        fcolor("colour", "Colour", "#1971c2"),
                    ],
                ),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#1971c2"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/metrics-dashboard.js"),
            include_str!("../recipes/thumbs/metrics-dashboard.svg"),
        ),
        builtin(
            "process-walkthrough",
            "Process walkthrough",
            "Slides",
            "Numbered steps joined by arrows, left to right or top to bottom.",
            vec![
                text("title", "Title", "Getting started"),
                param(
                    "layout",
                    "Layout",
                    ParamKind::Select,
                    json!("horizontal"),
                    true,
                    "",
                    &["horizontal", "vertical"],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
                param(
                    "steps",
                    "Steps",
                    ParamKind::ObjectList,
                    json!([
                        {"title": "Sign up", "body": "Create an account"},
                        {"title": "Verify email", "body": "Click the link we sent you"},
                        {"title": "Create workspace", "body": "Name your team"},
                        {"title": "Invite team", "body": "Add members by email"}
                    ]),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    Some(8),
                    vec![
                        ftext("title", "Step title", true, ""),
                        field(
                            "body",
                            "Step body",
                            ParamKind::Textarea,
                            true,
                            json!(""),
                            &[],
                            None,
                            None,
                        ),
                    ],
                ),
                param(
                    "accent",
                    "Accent colour",
                    ParamKind::Color,
                    json!("#1971c2"),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/process-walkthrough.js"),
            include_str!("../recipes/thumbs/process-walkthrough.svg"),
        ),
        builtin(
            "csv-to-dashboard",
            "CSV to dashboard",
            "Dashboards",
            "Chart the numeric columns of CSV text and place the CSV itself as an editable table beside it.",
            vec![
                text("title", "Title", "Sales by quarter"),
                text("chart_title", "Chart title", "Quarterly sales"),
                param(
                    "chart_type",
                    "Chart type",
                    ParamKind::Select,
                    json!("bar"),
                    true,
                    "",
                    &["bar", "line", "area", "donut"],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
                param(
                    "category_column",
                    "Category column (0-based)",
                    ParamKind::Integer,
                    json!(0),
                    true,
                    "The column whose values label the chart points.",
                    &[],
                    Some(0.0),
                    Some(50.0),
                    None,
                    Vec::new(),
                ),
                param(
                    "csv",
                    "CSV text",
                    ParamKind::Csv,
                    json!("Quarter,2025,2026\nQ1,120,140\nQ2,135,160\nQ3,128,171\nQ4,150,190\n"),
                    true,
                    "Header row plus data rows. Every other column that is at least half numeric becomes a chart series.",
                    &[],
                    None,
                    None,
                    Some(50),
                    Vec::new(),
                ),
            ],
            include_str!("../recipes/csv-to-dashboard.js"),
            include_str!("../recipes/thumbs/csv-to-dashboard.svg"),
        ),
        builtin(
            "selected-table-to-linked-chart",
            "Selected table to linked chart",
            "Dashboards",
            "A chart beside a table, linked to it with data_from so editing the table updates the chart.",
            vec![
                opt_text(
                    "table_id",
                    "Table element id",
                    "",
                    "Leave empty to use the first table on the canvas. The picker fills this from the selection when it can.",
                ),
                param(
                    "chart_type",
                    "Chart type",
                    ParamKind::Select,
                    json!("bar"),
                    true,
                    "",
                    &["bar", "line", "area", "donut"],
                    None,
                    None,
                    None,
                    Vec::new(),
                ),
                opt_text(
                    "title",
                    "Chart title",
                    "Sales from the selected table",
                    "Shown inside the chart. Leave empty for no chart title.",
                ),
            ],
            include_str!("../recipes/selected-table-to-linked-chart.js"),
            include_str!("../recipes/thumbs/selected-table-to-linked-chart.svg"),
        ),
        builtin(
            "timeline-from-events",
            "Timeline from events",
            "Timelines",
            "A native timeline element built from declared lanes, tracks and events.",
            vec![
                text("title", "Title", "Team timeline"),
                param(
                    "lanes",
                    "Lanes",
                    ParamKind::ObjectList,
                    json!([
                        {"id": "home", "label": "Home"},
                        {"id": "work", "label": "Work"}
                    ]),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    Some(30),
                    vec![
                        ftext("id", "Lane id", true, ""),
                        ftext("label", "Lane label", true, ""),
                    ],
                ),
                param(
                    "tracks",
                    "Tracks",
                    ParamKind::ObjectList,
                    json!([
                        {"id": "ana", "label": "Ana", "colour": "#e03131"},
                        {"id": "ivo", "label": "Ivo", "colour": "#1971c2"}
                    ]),
                    true,
                    "",
                    &[],
                    None,
                    None,
                    Some(50),
                    vec![
                        ftext("id", "Track id", true, ""),
                        ftext("label", "Track label", true, ""),
                        fcolor("colour", "Colour", "#e03131"),
                    ],
                ),
                param(
                    "events",
                    "Events",
                    ParamKind::ObjectList,
                    json!([
                        {"time": 1990, "verb": "start", "track": "ana", "lane": "home", "label": "Born"},
                        {"time": 2008, "verb": "move", "track": "ana", "lane": "work", "label": "First job"},
                        {"time": 2012, "verb": "start", "track": "ivo", "lane": "work", "label": "Joins"},
                        {"time": 2015, "verb": "event", "track": "ana", "lane": "", "label": "Promotion"},
                        {"time": 2018, "verb": "event", "track": "ivo", "lane": "", "label": "Team lead"},
                        {"time": 2020, "verb": "end", "track": "ana", "lane": "", "label": "Retires"},
                        {"time": 2022, "verb": "milestone", "track": "", "lane": "", "label": "Team review"}
                    ]),
                    true,
                    "Start and move need a lane. A milestone track of * (or empty) spans every lane. Each track's events must read in time order: start before move or event, end last.",
                    &[],
                    None,
                    None,
                    Some(200),
                    vec![
                        field(
                            "time",
                            "Time",
                            ParamKind::Number,
                            true,
                            json!(0),
                            &[],
                            None,
                            None,
                        ),
                        field(
                            "verb",
                            "Action",
                            ParamKind::Select,
                            true,
                            json!("event"),
                            &["start", "event", "move", "end", "milestone"],
                            None,
                            None,
                        ),
                        ftext("track", "Track id", false, ""),
                        ftext("lane", "Lane id", false, ""),
                        ftext("label", "Label", true, ""),
                    ],
                ),
            ],
            include_str!("../recipes/timeline-from-events.js"),
            include_str!("../recipes/thumbs/timeline-from-events.svg"),
        ),
    ]
}

/// The ids of the built-in recipes, in picker order.
pub fn builtin_recipe_ids() -> Vec<&'static str> {
    vec![
        "three-tier-application",
        "event-driven-architecture",
        "salesforce-integration",
        "deployment-diagram",
        "slide-title",
        "slide-comparison",
        "metrics-dashboard",
        "process-walkthrough",
        "csv-to-dashboard",
        "selected-table-to-linked-chart",
        "timeline-from-events",
    ]
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 60
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Whether a name may be a parameter or field key inside P.
fn valid_param_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !name.starts_with('_')
}

/// Whether a value may name an element, track or lane id in generated source.
fn valid_ref_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && !id.contains(char::is_whitespace)
        && !id.contains(|c: char| c.is_control())
}

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

struct Spec<'a> {
    kind: ParamKind,
    required: bool,
    options: &'a [String],
    min: Option<f64>,
    max: Option<f64>,
    max_length: Option<usize>,
    max_items: Option<usize>,
    item_fields: &'a [FieldDef],
}

impl<'a> Spec<'a> {
    fn of_param(p: &'a ParamDef) -> Self {
        Self {
            kind: p.kind,
            required: p.required,
            options: &p.options,
            min: p.min,
            max: p.max,
            max_length: p.max_length,
            max_items: p.max_items,
            item_fields: &p.item_fields,
        }
    }
    fn of_field(f: &'a FieldDef) -> Self {
        Self {
            kind: f.kind,
            required: f.required,
            options: &f.options,
            min: f.min,
            max: f.max,
            max_length: None,
            max_items: None,
            item_fields: &[],
        }
    }
}

fn check_count(count: usize, spec: &Spec, path: &str, errors: &mut Vec<String>) {
    let max = spec.max_items.unwrap_or(20);
    if spec.required && count == 0 {
        errors.push(format!("{path}: needs at least one item"));
    }
    if count > max {
        errors.push(format!("{path}: has {count} items, at most {max} allowed"));
    }
}

fn validate_text(
    value: &Value,
    spec: &Spec,
    path: &str,
    errors: &mut Vec<String>,
) -> Option<Value> {
    let Some(s) = value.as_str() else {
        errors.push(format!("{path}: expected text"));
        return None;
    };
    let limit = spec.max_length.unwrap_or(match spec.kind {
        ParamKind::Textarea => 5_000,
        _ => 200,
    });
    if s.chars().count() > limit {
        errors.push(format!("{path}: is longer than {limit} characters"));
    }
    if spec.required && s.trim().is_empty() {
        errors.push(format!("{path}: is empty"));
    }
    if spec.kind == ParamKind::Text && s.contains(['\n', '\r']) {
        errors.push(format!(
            "{path}: must be one line; use a multi-line field for longer text"
        ));
    }
    Some(json!(s))
}

/// Validates one value against a spec, pushing a problem per fault and
/// returning the normalized value (defaults filled for object fields).
fn validate_typed(
    value: &Value,
    spec: &Spec,
    path: &str,
    errors: &mut Vec<String>,
) -> Option<Value> {
    match spec.kind {
        ParamKind::Text | ParamKind::Textarea => validate_text(value, spec, path, errors),
        ParamKind::Color => {
            let Some(s) = value.as_str() else {
                errors.push(format!("{path}: expected a colour like #1971c2"));
                return None;
            };
            if !is_hex_color(s) {
                errors.push(format!("{path}: expected a colour like #1971c2"));
                return None;
            }
            Some(json!(s))
        }
        ParamKind::Number | ParamKind::Integer => {
            let Some(n) = value.as_f64().filter(|n| n.is_finite()) else {
                errors.push(format!("{path}: expected a number"));
                return None;
            };
            if spec.kind == ParamKind::Integer && (n.fract() != 0.0 || n.abs() > 9.0e15) {
                errors.push(format!("{path}: expected a whole number"));
                return None;
            }
            if let Some(min) = spec.min
                && n < min
            {
                errors.push(format!("{path}: must be at least {min}"));
            }
            if let Some(max) = spec.max
                && n > max
            {
                errors.push(format!("{path}: must be at most {max}"));
            }
            if spec.kind == ParamKind::Integer {
                Some(json!(n as i64))
            } else {
                Some(json!(n))
            }
        }
        ParamKind::Boolean => {
            if value.is_boolean() {
                Some(value.clone())
            } else {
                errors.push(format!("{path}: expected true or false"));
                None
            }
        }
        ParamKind::Select => {
            let Some(s) = value.as_str() else {
                errors.push(format!(
                    "{path}: expected one of {}",
                    spec.options.join(", ")
                ));
                return None;
            };
            if spec.options.iter().any(|o| o == s) {
                Some(json!(s))
            } else {
                errors.push(format!(
                    "{path}: {s} is not one of {}",
                    spec.options.join(", ")
                ));
                None
            }
        }
        ParamKind::StringList => {
            let Some(list) = value.as_array() else {
                errors.push(format!("{path}: expected a list of lines"));
                return None;
            };
            check_count(list.len(), spec, path, errors);
            let item_spec = Spec {
                kind: ParamKind::Text,
                required: true,
                options: &[],
                min: None,
                max: None,
                max_length: Some(200),
                max_items: None,
                item_fields: &[],
            };
            let mut out = Vec::new();
            let mut ok = true;
            for (i, item) in list.iter().enumerate() {
                match validate_typed(item, &item_spec, &format!("{path}[{i}]"), errors) {
                    Some(v) => out.push(v),
                    None => ok = false,
                }
            }
            ok.then_some(Value::Array(out))
        }
        ParamKind::ObjectList => {
            let Some(list) = value.as_array() else {
                errors.push(format!("{path}: expected a list of entries"));
                return None;
            };
            check_count(list.len(), spec, path, errors);
            let mut out = Vec::new();
            for (i, item) in list.iter().enumerate() {
                let ipath = format!("{path}[{i}]");
                let Some(obj) = item.as_object() else {
                    errors.push(format!("{ipath}: expected an entry object"));
                    continue;
                };
                let known: HashSet<&str> =
                    spec.item_fields.iter().map(|f| f.name.as_str()).collect();
                for key in obj.keys() {
                    if !known.contains(key.as_str()) {
                        errors.push(format!("{ipath}.{key}: unknown field"));
                    }
                }
                let mut row = Map::new();
                let mut ok = true;
                for f in spec.item_fields {
                    let present = obj.contains_key(&f.name);
                    let raw = obj
                        .get(&f.name)
                        .cloned()
                        .unwrap_or_else(|| f.default.clone());
                    if !present && f.required {
                        errors.push(format!("{ipath}.{}: is required", f.name));
                        ok = false;
                        continue;
                    }
                    let before = errors.len();
                    match validate_typed(
                        &raw,
                        &Spec::of_field(f),
                        &format!("{ipath}.{}", f.name),
                        errors,
                    ) {
                        Some(v) => {
                            row.insert(f.name.clone(), v);
                        }
                        None => ok = false,
                    }
                    if errors.len() > before {
                        ok = false;
                    }
                }
                if ok {
                    out.push(Value::Object(row));
                }
            }
            Some(Value::Array(out))
        }
        ParamKind::Csv => {
            let Some(s) = value.as_str() else {
                errors.push(format!("{path}: expected CSV text"));
                return None;
            };
            if s.chars().count() > 20_000 {
                errors.push(format!("{path}: is longer than 20000 characters"));
            }
            match parse_csv_rows(s) {
                Ok(rows) => {
                    let max_rows = spec.max_items.unwrap_or(50);
                    if rows.len() < 2 {
                        errors.push(format!(
                            "{path}: needs a header row and at least one data row"
                        ));
                    }
                    if rows.len() > max_rows {
                        errors.push(format!(
                            "{path}: has {} rows, at most {max_rows} allowed",
                            rows.len()
                        ));
                    }
                    if let Some(header) = rows.first() {
                        if !(2..=20).contains(&header.len()) {
                            errors
                                .push(format!("{path}: the header needs between 2 and 20 columns"));
                        }
                        let mut seen = HashSet::new();
                        for (c, cell) in header.iter().enumerate() {
                            let cell = cell.trim();
                            if cell.is_empty() {
                                errors.push(format!("{path}: header column {c} is empty"));
                            }
                            if !seen.insert(cell.to_lowercase()) {
                                errors.push(format!("{path}: header column {cell} appears twice"));
                            }
                        }
                        for (r, row) in rows.iter().enumerate().skip(1) {
                            if row.len() != header.len() {
                                errors.push(format!(
                                    "{path}: row {} has {} cells, the header has {}",
                                    r + 1,
                                    row.len(),
                                    header.len()
                                ));
                            }
                        }
                    }
                    Some(json!(s))
                }
                Err(e) => {
                    errors.push(format!("{path}: {e}"));
                    None
                }
            }
        }
    }
}

/// Parses CSV text with quoted fields, mirroring the template helper.
fn parse_csv_rows(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                '"' => quoted = true,
                ',' => {
                    row.push(std::mem::take(&mut cur));
                }
                '\n' => {
                    row.push(std::mem::take(&mut cur));
                    rows.push(std::mem::take(&mut row));
                }
                '\r' => {}
                _ => cur.push(c),
            }
        }
    }
    if quoted {
        return Err("a quoted field is never closed".into());
    }
    if !row.is_empty() || !cur.is_empty() {
        row.push(cur);
        rows.push(row);
    }
    Ok(rows
        .into_iter()
        .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
        .collect())
}

/// The number a CSV or table cell reads as, ignoring currency signs, percent
/// signs, spaces and thousands separators, or None when it is not numeric.
fn cell_number(s: &str) -> Option<f64> {
    let cleaned: String = s
        .trim()
        .chars()
        .filter(|c| !matches!(c, '$' | '%' | ' ' | '\t' | ','))
        .collect();
    if cleaned.is_empty() || cleaned == "-" {
        return None;
    }
    cleaned.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The parameter object every recipe starts from.
pub fn defaults(def: &RecipeDefinition) -> Value {
    let mut map = Map::new();
    for p in &def.params {
        map.insert(p.name.clone(), p.default.clone());
    }
    Value::Object(map)
}

/// Validates params for a recipe and returns the full normalized object with
/// defaults filled in. Unknown keys, out-of-range values and recipe-specific
/// faults (bad CSV shape, dangling timeline references) are all reported, one
/// problem per fault, and nothing is returned when any fault exists.
pub fn validate_params(def: &RecipeDefinition, params: &Value) -> Result<Value, RecipeError> {
    let mut errors: Vec<String> = Vec::new();
    let empty = Map::new();
    let input: &Map<String, Value> = match params {
        Value::Null => &empty,
        Value::Object(map) => map,
        _ => {
            return Err(RecipeError::invalid(
                "parameters must be a JSON object keyed by parameter name",
            ));
        }
    };
    let known: HashSet<&str> = def.params.iter().map(|p| p.name.as_str()).collect();
    for key in input.keys() {
        if !known.contains(key.as_str()) {
            errors.push(format!("{key}: unknown parameter for recipe {}", def.id));
        }
    }
    let mut normalized = Map::new();
    for p in &def.params {
        let raw = input
            .get(&p.name)
            .cloned()
            .unwrap_or_else(|| p.default.clone());
        if let Some(v) = validate_typed(&raw, &Spec::of_param(p), &p.name, &mut errors) {
            normalized.insert(p.name.clone(), v);
        }
    }
    if errors.is_empty() {
        errors.extend(specific_errors(def, &normalized));
    }
    if errors.is_empty() {
        Ok(Value::Object(normalized))
    } else {
        Err(RecipeError::Invalid(errors))
    }
}

fn specific_errors(def: &RecipeDefinition, params: &Map<String, Value>) -> Vec<String> {
    match def.id.as_str() {
        "metrics-dashboard" => metrics_dashboard_errors(params),
        "csv-to-dashboard" => csv_dashboard_errors(params),
        "timeline-from-events" => timeline_errors(params),
        "selected-table-to-linked-chart" => {
            let mut errors = Vec::new();
            if let Some(id) = params.get("table_id").and_then(Value::as_str)
                && !id.is_empty()
                && !valid_ref_id(id)
            {
                errors.push("table_id: must be an element id with no spaces".into());
            }
            errors
        }
        _ => Vec::new(),
    }
}

/// Every metric card shares the one chart axis, so mixed units (EUR k next
/// to % next to a bare count) would plot incomparable numbers as if they
/// were one quantity. Refuse them by index and unit, telling the caller to
/// convert to a common unit -- the same rule the template repeats, so a
/// copied user recipe refuses too when it runs.
fn metrics_dashboard_errors(params: &Map<String, Value>) -> Vec<String> {
    let metrics = as_objects(params, "metrics");
    let mut errors = Vec::new();
    let Some(first) = metrics.first() else {
        return errors;
    };
    let shared = obj_str(first, "unit").trim();
    for (i, metric) in metrics.iter().enumerate().skip(1) {
        let unit = obj_str(metric, "unit").trim();
        if unit.eq_ignore_ascii_case(shared) {
            continue;
        }
        let label = obj_str(metric, "label");
        let convert_to = if shared.is_empty() {
            "a bare count (set every unit to empty and convert the values to counts)".to_string()
        } else {
            format!("{shared:?} (for example express every value in EUR k)")
        };
        errors.push(format!(
            "metrics[{i}].unit: {unit:?} differs from metrics[0].unit {shared:?}; all metrics share one chart axis, so give every metric the same unit and convert {label:?} to {convert_to}, or remove {label:?} from this chart"
        ));
    }
    errors
}

fn csv_dashboard_errors(params: &Map<String, Value>) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(csv) = params.get("csv").and_then(Value::as_str) else {
        return errors;
    };
    let Ok(rows) = parse_csv_rows(csv) else {
        return errors;
    };
    if rows.is_empty() {
        return errors;
    }
    let header = &rows[0];
    let cat = params
        .get("category_column")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if cat < 0 || cat as usize >= header.len() {
        errors.push(format!(
            "category_column: column {cat} is outside the CSV, which has {} columns",
            header.len()
        ));
        return errors;
    }
    let data = &rows[1..];
    let mut any_series = false;
    for (c, name) in header.iter().enumerate() {
        if c == cat as usize {
            continue;
        }
        let numeric = data.iter().filter(|r| cell_number(&r[c]).is_some()).count();
        if numeric > 0 && numeric * 2 >= data.len() {
            any_series = true;
        } else {
            let _ = name;
        }
    }
    if !any_series {
        errors.push(
            "csv: no column beside the category column is mostly numeric, so there is nothing to chart".into(),
        );
    }
    errors
}

fn as_objects<'a>(params: &'a Map<String, Value>, key: &str) -> Vec<&'a Map<String, Value>> {
    params
        .get(key)
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

fn obj_str<'a>(obj: &'a Map<String, Value>, key: &str) -> &'a str {
    obj.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The timeline source a template builds from validated parameters, used to
/// check the source with the real parser before any code runs.
fn timeline_source(params: &Map<String, Value>) -> String {
    let mut lines = vec!["timeline".to_string()];
    for lane in as_objects(params, "lanes") {
        lines.push(format!(
            "lane {} {}",
            obj_str(lane, "id"),
            obj_str(lane, "label")
        ));
    }
    for track in as_objects(params, "tracks") {
        lines.push(format!(
            "track {} {} {}",
            obj_str(track, "id"),
            obj_str(track, "colour"),
            obj_str(track, "label")
        ));
    }
    for ev in as_objects(params, "events") {
        let time = ev.get("time").and_then(Value::as_f64).unwrap_or(0.0);
        let track = obj_str(ev, "track");
        let lane = obj_str(ev, "lane");
        let label = obj_str(ev, "label");
        let line = match obj_str(ev, "verb") {
            "start" => format!("{time} start {track} {lane} {label}"),
            "move" => format!("{time} move {track} {lane} {label}"),
            "event" => format!("{time} event {track} {label}"),
            "end" => format!("{time} end {track} {label}"),
            _ => {
                let track = if track.is_empty() { "*" } else { track };
                format!("{time} milestone {track} {label}")
            }
        };
        lines.push(line);
    }
    lines.join("\n")
}

fn timeline_errors(params: &Map<String, Value>) -> Vec<String> {
    let mut errors = Vec::new();
    let lanes = as_objects(params, "lanes");
    let tracks = as_objects(params, "tracks");
    let events = as_objects(params, "events");
    let mut lane_ids = HashSet::new();
    for (i, lane) in lanes.iter().enumerate() {
        let id = obj_str(lane, "id");
        if !valid_ref_id(id) || id.contains('*') || id.split_whitespace().count() != 1 {
            errors.push(format!("lanes[{i}].id: must be one id word with no spaces"));
        }
        if !lane_ids.insert(id.to_string()) {
            errors.push(format!("lanes[{i}].id: lane {id} is declared twice"));
        }
    }
    let mut track_ids = HashSet::new();
    for (i, track) in tracks.iter().enumerate() {
        let id = obj_str(track, "id");
        if !valid_ref_id(id) || id.contains('*') || id.split_whitespace().count() != 1 {
            errors.push(format!(
                "tracks[{i}].id: must be one id word with no spaces"
            ));
        }
        if !track_ids.insert(id.to_string()) {
            errors.push(format!("tracks[{i}].id: track {id} is declared twice"));
        }
    }
    for (i, ev) in events.iter().enumerate() {
        let verb = obj_str(ev, "verb");
        let track = obj_str(ev, "track");
        let lane = obj_str(ev, "lane");
        let wide = track.is_empty() || track == "*";
        if verb == "milestone" {
            if !wide && !track_ids.contains(track) {
                errors.push(format!("events[{i}].track: track {track} is not declared"));
            }
        } else if wide {
            errors.push(format!("events[{i}].track: {verb} needs a declared track"));
        } else if !track_ids.contains(track) {
            errors.push(format!("events[{i}].track: track {track} is not declared"));
        }
        if verb == "start" || verb == "move" {
            if lane.is_empty() {
                errors.push(format!("events[{i}].lane: {verb} needs a lane"));
            } else if !lane_ids.contains(lane) {
                errors.push(format!("events[{i}].lane: lane {lane} is not declared"));
            }
        }
    }
    if errors.is_empty()
        && let Err(e) = crate::timeline::parse(&timeline_source(params))
    {
        errors.push(format!("events: the timeline does not read: {e}"));
    }
    errors
}

// ---------------------------------------------------------------------------
// Resolution: parameters to PsychoScript source
// ---------------------------------------------------------------------------

/// Helpers every generated program starts with, inside its function scope so
/// nothing persists between runs on either script engine.
const PRELUDE: &str = r##"function __pre(base, suffix) {
  var sfx = suffix || 'root';
  var ids = canvas.ids();
  var p = base;
  var n = 2;
  while (ids.indexOf(p + sfx) >= 0) { p = base + n + '_'; n = n + 1; }
  return p;
}
function __csv(text) {
  var rows = [];
  var row = [];
  var cur = '';
  var q = false;
  for (var i = 0; i < text.length; i++) {
    var c = text.charAt(i);
    if (q) {
      if (c === '"') {
        if (text.charAt(i + 1) === '"') { cur += '"'; i = i + 1; } else { q = false; }
      } else { cur += c; }
    } else if (c === '"') { q = true; }
    else if (c === ',') { row.push(cur); cur = ''; }
    else if (c === '\n') { row.push(cur); cur = ''; rows.push(row); row = []; }
    else if (c !== '\r') { cur += c; }
  }
  if (row.length > 0 || cur.length > 0) { row.push(cur); rows.push(row); }
  var out = [];
  for (var r = 0; r < rows.length; r++) {
    var empty = true;
    for (var k = 0; k < rows[r].length; k++) { if (rows[r][k].trim() !== '') { empty = false; } }
    if (!empty) { out.push(rows[r]); }
  }
  return out;
}
function __num(s) {
  if (s === null || s === undefined) { return null; }
  var t = '';
  var str = String(s);
  for (var i = 0; i < str.length; i++) {
    var c = str.charAt(i);
    if (c !== '$' && c !== '%' && c !== ' ' && c !== ',') { t += c; }
  }
  if (t === '' || t === '-') { return null; }
  var v = parseFloat(t);
  return isNaN(v) ? null : v;
}
function __tw(s, size) {
  var str = String(s === null || s === undefined ? '' : s);
  var w = 0;
  for (var i = 0; i < str.length; i++) {
    var c = str.charAt(i);
    var f = 0.56;
    if (c === ' ' || c === 'i' || c === 'l' || c === 'j' || c === '.' || c === ',' || c === ':' || c === ';' || c === "'" || c === '!' || c === '|') { f = 0.30; }
    else if (c === 'm' || c === 'w' || c === 'M' || c === 'W' || c === '@' || c === '%') { f = 0.86; }
    else if (c >= 'A' && c <= 'Z') { f = 0.68; }
    else if (c >= '0' && c <= '9') { f = 0.60; }
    else if (c === '-' || c === '/' || c === '_' || c === '(' || c === ')' || c === '+') { f = 0.38; }
    w += f * size;
  }
  return Math.ceil(w * 1.12);
}
function __wrap(s, maxWidth, size) {
  var out = [];
  var paras = String(s === null || s === undefined ? '' : s).split('\n');
  for (var p = 0; p < paras.length; p++) {
    var words = paras[p].split(' ');
    var line = '';
    for (var i = 0; i < words.length; i++) {
      var word = words[i];
      if (word === '') { continue; }
      while (__tw(word, size) > maxWidth && word.length > 1) {
        var cut = 1;
        while (cut < word.length && __tw(word.slice(0, cut + 1), size) <= maxWidth) { cut = cut + 1; }
        if (line !== '') { out.push(line); line = ''; }
        out.push(word.slice(0, cut));
        word = word.slice(cut);
      }
      if (line === '') { line = word; }
      else if (__tw(line + ' ' + word, size) <= maxWidth) { line = line + ' ' + word; }
      else { out.push(line); line = word; }
    }
    out.push(line);
  }
  return out.join('\n');
}
function __lines(s, maxWidth, size) {
  return __wrap(s, maxWidth, size).split('\n').length;
}
function __hgap(label, pad) {
  var w = __tw(label, 13);
  if (w > 180) { w = 180; }
  return w + (pad || 56);
}
function __vgap(label, pad) {
  var lines = __lines(label, 180, 13);
  if (lines > 8) { lines = 8; }
  return lines * 19 + (pad || 40);
}
function __text(id, x, y, label, size, width, align, color) {
  var o = { id: id, kind: 'text', at: [x, y], box: [width, Math.ceil(size * 1.45)], label: String(label === null || label === undefined ? '' : label), font_size: size, align: align || 'left' };
  if (color) { o.color = color; }
  return o;
}
"##;

/// A JSON text safe to embed as a JavaScript literal: serde escaping plus the
/// two line separators JavaScript strings historically reject, and "<" so a
/// value can never close a surrounding script element in an HTML preview.
fn json_literal(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".into())
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
        .replace('<', "\\u003c")
}

/// The placeholder names a template uses, in order, without the braces.
fn placeholders(template: &str) -> Result<Vec<String>, RecipeError> {
    let mut names = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            return Err(RecipeError::Template(
                "a template placeholder is never closed with }}".into(),
            ));
        };
        let name = after[..close].trim();
        if name.is_empty() {
            return Err(RecipeError::Template(
                "a template placeholder is empty".into(),
            ));
        }
        names.push(name.to_string());
        rest = &after[close + 2..];
    }
    Ok(names)
}

fn substitute(template: &str, values: &Map<String, Value>) -> Result<String, RecipeError> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let close = after.find("}}").ok_or_else(|| {
            RecipeError::Template("a template placeholder is never closed with }}".into())
        })?;
        let name = after[..close].trim();
        let Some(value) = values.get(name) else {
            return Err(RecipeError::Template(format!(
                "the template uses {{{{{name}}}}}, which is not a parameter of this recipe"
            )));
        };
        out.push_str(&json_literal(value));
        rest = &after[close + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Resolves a recipe with parameters to the PsychoScript source an editor run
/// would execute: validated parameters as one JSON object P (with _at and
/// _prefix), the shared helpers, then the template body, all inside a function
/// so top-level declarations never persist between runs on either engine.
/// The returned code still runs only when the caller runs it.
pub fn resolve(
    def: &RecipeDefinition,
    params: &Value,
    placement: Placement,
) -> Result<String, RecipeError> {
    // A script recipe is its program with the parameters declared as `params`; placement does not apply.
    if def.program {
        return program::program_code(def, params);
    }
    let normalized = validate_params(def, params)?;
    let mut errors = Vec::new();
    if !placement
        .at
        .iter()
        .all(|n| n.is_finite() && n.abs() <= 1.0e6)
    {
        errors.push("placement: the corner must be a finite position within the canvas".into());
    }
    if let Some(prefix) = &placement.prefix
        && !valid_ref_id(prefix)
    {
        errors.push("placement prefix: must be an id prefix with no spaces".into());
    }
    if !errors.is_empty() {
        return Err(RecipeError::Invalid(errors));
    }
    let Some(mut p) = normalized.as_object().cloned() else {
        return Err(RecipeError::invalid("parameters must be a JSON object"));
    };
    p.insert("_at".into(), json!(placement.at));
    p.insert(
        "_prefix".into(),
        placement.prefix.as_ref().map_or(Value::Null, |s| json!(s)),
    );
    let body = substitute(&def.template, &p)?;
    let code = format!(
        "(function () {{\nvar P = {};\n{}{}\n}})();\n",
        json_literal(&Value::Object(p)),
        PRELUDE,
        body
    );
    if code.chars().count() > crate::canvas_api::script::MAX_SOURCE {
        return Err(RecipeError::Template(format!(
            "the resolved program is longer than {} characters; shorten a parameter value",
            crate::canvas_api::script::MAX_SOURCE
        )));
    }
    Ok(code)
}

/// resolve by id, looking the recipe up in the catalog for dir (the built-ins
/// plus the user recipes kept in dir, or the default user folder when None).
pub fn resolve_by_id(
    id: &str,
    params: &Value,
    placement: Placement,
    dir: Option<&Path>,
) -> Result<String, RecipeError> {
    let def = find_recipe(id, dir)?;
    resolve(&def, params, placement)
}

/// Validates a whole recipe definition: the slug, the editable title, the
/// parameter schema (unique names, defaults that pass their own rules) and
/// the template (size, and placeholders that name real parameters). Used for
/// built-ins and saved recipes alike; a definition that fails is never run.
pub fn validate_definition(def: &RecipeDefinition) -> Result<(), RecipeError> {
    let mut errors = Vec::new();
    if !valid_slug(&def.id) {
        errors.push(format!(
            "id: {} is not a recipe slug (lowercase words joined by dashes)",
            def.id
        ));
    }
    if def.source == RecipeSource::User && builtin_recipe_ids().contains(&def.id.as_str()) {
        errors.push(format!(
            "id: {} is a built-in recipe; save yours under a different id",
            def.id
        ));
    }
    let title = def.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE {
        errors.push(format!("title: needs 1 to {MAX_TITLE} characters"));
    }
    if def.category.trim().is_empty()
        || def.category.chars().count() > 60
        || def.category.contains(['\n', '\r'])
    {
        errors.push("category: needs one line of at most 60 characters".into());
    }
    if def.description.chars().count() > MAX_DESCRIPTION {
        errors.push(format!("description: at most {MAX_DESCRIPTION} characters"));
    }
    // A panel recipe needs a parameter (its form); a script recipe may take none.
    if (def.params.is_empty() && !def.program) || def.params.len() > MAX_PARAMS {
        errors.push(format!("params: needs 1 to {MAX_PARAMS} parameters"));
    }
    let mut names = HashSet::new();
    for p in &def.params {
        if !valid_param_name(&p.name) {
            errors.push(format!(
                "params: {} is not a parameter name (a-z, then letters, digits or _)",
                p.name
            ));
            continue;
        }
        if !names.insert(p.name.clone()) {
            errors.push(format!("params: {} is declared twice", p.name));
        }
        if p.kind == ParamKind::Select && p.options.is_empty() {
            errors.push(format!(
                "{}.options: a select needs at least one option",
                p.name
            ));
        }
        if p.kind == ParamKind::ObjectList {
            if p.item_fields.is_empty() || p.item_fields.len() > MAX_FIELDS {
                errors.push(format!("{}.fields: needs 1 to {MAX_FIELDS} fields", p.name));
            }
            let mut field_names = HashSet::new();
            for f in &p.item_fields {
                if !valid_param_name(&f.name) {
                    errors.push(format!("{}.fields: {} is not a field name", p.name, f.name));
                }
                if !field_names.insert(f.name.clone()) {
                    errors.push(format!("{}.fields: {} is declared twice", p.name, f.name));
                }
                if !f.kind.is_scalar() {
                    errors.push(format!(
                        "{}.{}: a field cannot be a list or CSV",
                        p.name, f.name
                    ));
                }
                let mut ferrs = Vec::new();
                // A required field's declared default is a placeholder (a
                // missing required field is an error, never filled), so only
                // its type and bounds are checked here, not its emptiness.
                let mut fspec = Spec::of_field(f);
                fspec.required = false;
                validate_typed(
                    &f.default,
                    &fspec,
                    &format!("{}.{} default", p.name, f.name),
                    &mut ferrs,
                );
                errors.extend(ferrs);
            }
        }
        let mut perrs = Vec::new();
        validate_typed(
            &p.default,
            &Spec::of_param(p),
            &format!("{} default", p.name),
            &mut perrs,
        );
        errors.extend(perrs);
    }
    let template_chars = def.template.chars().count();
    if template_chars == 0 || template_chars > MAX_TEMPLATE_CHARS {
        errors.push(format!(
            "template: needs 1 to {MAX_TEMPLATE_CHARS} characters"
        ));
    }
    // A script recipe's template is a program: its text is never substituted, so braces are only code.
    if !def.program {
        match placeholders(&def.template) {
            Ok(used) => {
                for name in used {
                    if name != "_at" && name != "_prefix" && !names.contains(&name) {
                        errors.push(format!(
                            "template: {{{{{name}}}}} is not a declared parameter"
                        ));
                    }
                }
            }
            Err(e) => errors.push(e.to_string()),
        }
    }
    if let Some(svg) = &def.thumbnail_svg {
        if svg.len() > MAX_THUMBNAIL_BYTES {
            errors.push("thumbnail: larger than 64 KiB".into());
        } else if !svg.trim().is_empty() && !is_svg(svg) {
            errors.push("thumbnail: is not an SVG document".into());
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(RecipeError::Invalid(errors))
    }
}

fn is_svg(text: &str) -> bool {
    roxmltree::Document::parse(text).is_ok_and(|doc| doc.root_element().tag_name().name() == "svg")
}

// ---------------------------------------------------------------------------
// Selected-table support
// ---------------------------------------------------------------------------

fn validate_table_for_chart(el: &crate::scene::Element) -> Result<(), RecipeError> {
    if el.kind != "table" {
        return Err(RecipeError::invalid(format!(
            "{} is a {}, not a table",
            el.id, el.kind
        )));
    }
    let Some(table) = el.table.as_ref() else {
        return Err(RecipeError::invalid(format!("{} has no table rows", el.id)));
    };
    if !table.row_ids.is_empty() {
        return Err(RecipeError::invalid(format!(
            "{} is an ERD table; link a chart to an ordinary table instead",
            el.id
        )));
    }
    if table.rows.len() < 2 {
        return Err(RecipeError::invalid(format!(
            "table {} needs a header row and at least one data row",
            el.id
        )));
    }
    let cols = table.rows[0].len();
    if cols < 2 {
        return Err(RecipeError::invalid(format!(
            "table {} needs at least two columns (a category column and a value column)",
            el.id
        )));
    }
    if table.rows[0].iter().any(|c| c.trim().is_empty()) {
        return Err(RecipeError::invalid(format!(
            "table {} has an empty header cell",
            el.id
        )));
    }
    for c in 1..cols {
        let mut any = false;
        for (r, row) in table.rows.iter().enumerate().skip(1) {
            let cell = row.get(c).map(String::as_str).unwrap_or("");
            if cell.trim().is_empty() {
                continue;
            }
            if cell_number(cell).is_none() {
                return Err(RecipeError::invalid(format!(
                    "table {} cell row {r}, column {c} ({cell}) is not a number; a linked chart needs numeric data columns",
                    el.id
                )));
            }
            any = true;
        }
        if !any {
            return Err(RecipeError::invalid(format!(
                "table {} column {} has no numeric values to chart",
                el.id, table.rows[0][c]
            )));
        }
    }
    Ok(())
}

/// The linked-chart source text for a table id, in the chart format the chart
/// element keeps: a data_from line and no data block, so the chart follows
/// edits to the table.
pub fn linked_chart_source(table_id: &str, chart_type: &str, title: &str) -> String {
    let mut src = format!("chart {chart_type}\n");
    let title = title.replace(['\n', '\r'], " ");
    if !title.trim().is_empty() {
        src.push_str(&format!("title {}\n", title.trim()));
    }
    src.push_str("labels values\n");
    src.push_str(&format!("data_from {table_id}\n"));
    src
}

/// Parameters for selected-table-to-linked-chart built from a table element
/// already in a document: the checks a picker can explain before inserting,
/// including that the data columns really are numeric.
pub fn table_chart_params(
    document: &crate::scene::Document,
    table_id: &str,
    chart_type: &str,
    title: &str,
) -> Result<Value, RecipeError> {
    if !matches!(chart_type, "bar" | "line" | "area" | "donut") {
        return Err(RecipeError::invalid(format!(
            "chart_type: {chart_type} is not one of bar, line, area, donut"
        )));
    }
    if title.contains(['\n', '\r']) || title.chars().count() > 200 {
        return Err(RecipeError::invalid(
            "title: must be one line of at most 200 characters",
        ));
    }
    let Some(el) = document.elements.iter().find(|e| e.id == table_id) else {
        return Err(RecipeError::NotFound(table_id.into()));
    };
    validate_table_for_chart(el)?;
    Ok(json!({
        "table_id": table_id,
        "chart_type": chart_type,
        "title": title,
    }))
}

/// resolve with a document in hand. For the linked-chart recipe this pins
/// table_id: the given id, or the document's only ordinary table when the
/// parameter is empty (several tables means the caller must choose). Without
/// a document the template finds the first table at run time instead.
pub fn resolve_for_document(
    def: &RecipeDefinition,
    params: &Value,
    placement: Placement,
    document: Option<&crate::scene::Document>,
) -> Result<String, RecipeError> {
    if def.id != "selected-table-to-linked-chart" {
        return resolve(def, params, placement);
    }
    let mut map = match params {
        Value::Null => Map::new(),
        Value::Object(map) => map.clone(),
        _ => return resolve(def, params, placement),
    };
    if let Some(document) = document {
        let given = map
            .get("table_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let table_id = if given.is_empty() {
            let tables: Vec<&crate::scene::Element> = document
                .elements
                .iter()
                .filter(|e| {
                    e.kind == "table" && e.table.as_ref().is_some_and(|t| t.row_ids.is_empty())
                })
                .collect();
            match tables.as_slice() {
                [only] => only.id.clone(),
                [] => {
                    return Err(RecipeError::invalid(
                        "no ordinary table in this document; select a table first",
                    ));
                }
                many => {
                    let ids: Vec<&str> = many.iter().map(|e| e.id.as_str()).collect();
                    return Err(RecipeError::invalid(format!(
                        "table_id is required: this document has {} tables ({})",
                        many.len(),
                        ids.join(", ")
                    )));
                }
            }
        } else {
            given
        };
        let Some(el) = document.elements.iter().find(|e| e.id == table_id) else {
            return Err(RecipeError::NotFound(table_id));
        };
        validate_table_for_chart(el)?;
        map.insert("table_id".into(), json!(table_id));
    }
    resolve(def, &Value::Object(map), placement)
}

// ---------------------------------------------------------------------------
// Insertion into a draft (the editor hook)
// ---------------------------------------------------------------------------

/// Resolves and runs a recipe against a draft as one script run: the editor
/// should wrap this in a single history step, so one undo removes the whole
/// recipe. On failure the run rolls the draft back whole (the script
/// runner's default), added_ids is empty, and ok is false with the reason.
pub fn insert_recipe(
    draft: &mut crate::canvas_api::Draft,
    def: &RecipeDefinition,
    params: &Value,
    placement: Placement,
    host: &mut dyn crate::canvas_api::Host,
) -> Result<RecipeRun, RecipeError> {
    let code = resolve(def, params, placement)?;
    let before: HashSet<String> = draft
        .document
        .elements
        .iter()
        .map(|e| e.id.clone())
        .collect();
    let outcome = crate::canvas_api::script::run_in(
        draft,
        &code,
        &crate::canvas_api::script::Context::default(),
        host,
    );
    let added_ids: Vec<String> = draft
        .document
        .elements
        .iter()
        .filter(|e| !before.contains(&e.id))
        .map(|e| e.id.clone())
        .collect();
    Ok(RecipeRun {
        code,
        added_ids,
        revision: draft.revision,
        ok: outcome.ok,
        engine: outcome.engine.to_string(),
        error: outcome
            .error
            .as_ref()
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

// ---------------------------------------------------------------------------
// User recipe storage
// ---------------------------------------------------------------------------

/// The folder user recipes are kept in: the recipes folder of the app data
/// directory, beside stamps.
pub fn user_recipes_dir() -> PathBuf {
    crate::paths::data_dir().join("recipes")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserRecipeFile {
    format: String,
    id: String,
    title: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    description: String,
    params: Vec<ParamDef>,
    template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thumbnail_svg: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    program: bool,
}

impl From<&RecipeDefinition> for UserRecipeFile {
    fn from(def: &RecipeDefinition) -> Self {
        Self {
            format: USER_FORMAT.into(),
            id: def.id.clone(),
            title: def.title.clone(),
            category: def.category.clone(),
            description: def.description.clone(),
            params: def.params.clone(),
            template: def.template.clone(),
            thumbnail_svg: def.thumbnail_svg.clone(),
            program: def.program,
        }
    }
}

/// A copy of a recipe the person can save under their own name: same
/// parameters and template, a fresh slug id derived from the new title, and
/// the user source. The title stays editable afterwards.
pub fn as_user_recipe(def: &RecipeDefinition, new_title: &str) -> RecipeDefinition {
    let mut copy = def.clone();
    copy.id = slug_of_title(new_title);
    copy.title = new_title.trim().chars().take(MAX_TITLE).collect();
    if copy.title.is_empty() {
        copy.title = "My recipe".into();
    }
    copy.source = RecipeSource::User;
    copy
}

/// A file-name safe slug from a title: lowercase words joined by dashes.
pub fn slug_of_title(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(60).collect();
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "my-recipe".to_owned()
    } else {
        out.to_owned()
    }
}

fn user_file_of(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.recipe.json"))
}

fn file_to_definition(file: UserRecipeFile, path: &Path) -> Result<RecipeDefinition, RecipeError> {
    if file.format != USER_FORMAT {
        return Err(RecipeError::Storage(format!(
            "{}: not a {USER_FORMAT} file",
            path.display()
        )));
    }
    let def = RecipeDefinition {
        id: file.id,
        title: file.title,
        category: file.category,
        description: file.description,
        source: RecipeSource::User,
        params: file.params,
        template: file.template,
        thumbnail_svg: file.thumbnail_svg,
        program: file.program,
    };
    validate_definition(&def)?;
    Ok(def)
}

fn load_user_file(path: &Path) -> Result<RecipeDefinition, RecipeError> {
    let bytes = crate::persistence::read_regular_bounded(path, MAX_USER_FILE_BYTES)
        .map_err(RecipeError::Storage)?
        .ok_or_else(|| RecipeError::Storage(format!("{}: no such file", path.display())))?;
    let file: UserRecipeFile = serde_json::from_slice(&bytes)
        .map_err(|e| RecipeError::Storage(format!("{}: {e}", path.display())))?;
    let def = file_to_definition(file, path)?;
    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".recipe.json"))
        .unwrap_or("");
    if stem != def.id {
        return Err(RecipeError::Storage(format!(
            "{}: the file name does not match the recipe id {}",
            path.display(),
            def.id
        )));
    }
    Ok(def)
}

/// Every readable user recipe in a folder, by title, plus one warning per
/// skipped file. A file that does not parse, is too large, or fails
/// validation is skipped and reported; it is never run.
pub fn list_user_recipes(dir: &Path) -> (Vec<RecipeDefinition>, Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (Vec::new(), Vec::new());
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".recipe.json"))
        })
        .collect();
    paths.sort();
    let mut recipes = Vec::new();
    let mut warnings = Vec::new();
    for path in paths {
        match load_user_file(&path) {
            Ok(def) => recipes.push(def),
            Err(e) => warnings.push(format!("skipped {}: {e}", path.display())),
        }
    }
    recipes.sort_by_key(|d| d.title.to_lowercase());
    (recipes, warnings)
}

/// Loads one saved recipe by id from a folder.
pub fn load_user_recipe(dir: &Path, id: &str) -> Result<RecipeDefinition, RecipeError> {
    if !valid_slug(id) {
        return Err(RecipeError::invalid(format!("{id} is not a recipe slug")));
    }
    load_user_file(&user_file_of(dir, id))
}

/// Saves a user recipe (see as_user_recipe for copies of built-ins) as
/// <id>.recipe.json in a folder, atomically. Saving under an existing user id
/// replaces that recipe; built-in ids are refused so a saved recipe can never
/// shadow a built-in. Returns the recipe id.
pub fn save_user_recipe(dir: &Path, def: &RecipeDefinition) -> Result<String, RecipeError> {
    if def.source != RecipeSource::User {
        return Err(RecipeError::invalid(
            "mark the recipe as a user recipe first (as_user_recipe does this for copies of built-ins)",
        ));
    }
    validate_definition(def)?;
    crate::migrate::write_allowed().map_err(RecipeError::Storage)?;
    crate::canvas_api::render::private_directory(dir).map_err(RecipeError::Storage)?;
    let file = UserRecipeFile::from(def);
    let bytes =
        serde_json::to_vec_pretty(&file).map_err(|e| RecipeError::Storage(e.to_string()))?;
    crate::canvas_api::render::replace_private(&user_file_of(dir, &def.id), &bytes)
        .map_err(RecipeError::Storage)?;
    Ok(def.id.clone())
}

/// Deletes a saved user recipe by id. Built-in ids are refused.
pub fn delete_user_recipe(dir: &Path, id: &str) -> Result<(), RecipeError> {
    if !valid_slug(id) {
        return Err(RecipeError::invalid(format!("{id} is not a recipe slug")));
    }
    if builtin_recipe_ids().contains(&id) {
        return Err(RecipeError::invalid(format!(
            "{id} is a built-in recipe and cannot be deleted"
        )));
    }
    crate::migrate::write_allowed().map_err(RecipeError::Storage)?;
    std::fs::remove_file(user_file_of(dir, id))
        .map_err(|e| RecipeError::Storage(format!("cannot delete {id}: {e}")))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Catalog access and thumbnails
// ---------------------------------------------------------------------------

/// The full catalog: built-ins first, then the user recipes in dir (the
/// default user folder when dir is None), plus a warning per skipped file.
pub fn catalog(dir: Option<&Path>) -> (Vec<RecipeDefinition>, Vec<String>) {
    let folder = dir.map(Path::to_path_buf).unwrap_or_else(user_recipes_dir);
    let (mut user, warnings) = list_user_recipes(&folder);
    let mut all = builtin_recipes();
    all.append(&mut user);
    (all, warnings)
}

/// Finds one recipe by id in the catalog for dir (see catalog).
pub fn find_recipe(id: &str, dir: Option<&Path>) -> Result<RecipeDefinition, RecipeError> {
    let (all, _) = catalog(dir);
    all.into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| RecipeError::NotFound(id.into()))
}

/// The editable preview thumbnail of a recipe (SVG text), when it has one.
pub fn thumbnail_svg(def: &RecipeDefinition) -> Option<&str> {
    def.thumbnail_svg
        .as_deref()
        .filter(|s| !s.trim().is_empty())
}

/// Writes each recipe's thumbnail to dir as <id>.svg and returns the paths
/// written, in order. Recipes without a thumbnail are skipped.
pub fn write_thumbnails(
    dir: &Path,
    defs: &[RecipeDefinition],
) -> Result<Vec<PathBuf>, RecipeError> {
    std::fs::create_dir_all(dir)
        .map_err(|e| RecipeError::Storage(format!("cannot create {}: {e}", dir.display())))?;
    let mut written = Vec::new();
    for def in defs {
        if let Some(svg) = thumbnail_svg(def) {
            let path = dir.join(format!("{}.svg", def.id));
            std::fs::write(&path, svg).map_err(|e| {
                RecipeError::Storage(format!("cannot write {}: {e}", path.display()))
            })?;
            written.push(path);
        }
    }
    Ok(written)
}
