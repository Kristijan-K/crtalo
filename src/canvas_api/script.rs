//! The `script` tool: one MCP call runs a confined JavaScript program (psychoscript) against a draft.
//! See docs/next/script-tool.md. Experimental, behind `CRTALO_SCRIPT=1`.
use super::{Draft, Host, Picture, ToolResult};
use serde_json::Value;

/// The drawing tools a program may call as `canvas.<name>(args)`.
pub const TOOLS: &[&str] = &[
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
    "get_state",
    "look",
];

/// The longest program accepted, in characters.
pub const MAX_SOURCE: usize = 200_000;
/// Tool calls one run may make.
pub const MAX_CALLS: usize = 2_000;

/// Whether `CRTALO_SCRIPT` turns the tool on (`1`, `true` or `on`).
pub fn enabled() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED.with(std::cell::Cell::get) {
        return on;
    }
    std::env::var("CRTALO_SCRIPT")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on"))
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Tests: turn the tool on or off for this thread only, whatever the environment says.
#[cfg(test)]
pub fn force_enabled(on: Option<bool>) {
    FORCED.with(|f| f.set(on));
}

/// What one run did.
#[derive(Debug, Default)]
pub struct ScriptOutcome {
    pub ok: bool,
    /// What the program returned (JSON), `Value::Null` when nothing or on failure.
    pub value: Value,
    /// `{kind, message, location?}` on failure.
    pub error: Option<Value>,
    pub logs: Vec<String>,
    /// Tool calls made.
    pub calls: usize,
    /// `{call, tool}` of the tool call whose error ended the run uncaught, if that is how it ended.
    pub failed_call: Option<Value>,
    /// `{call, tool, warning}` for each warning a tool result carried.
    pub warnings: Vec<Value>,
    /// PNGs from `canvas.look`, oldest first.
    pub pictures: Vec<Picture>,
}

/// Runs `code` against the draft. On failure the draft is exactly as it was before the run.
pub fn run(draft: &mut Draft, code: &str, host: &mut dyn Host) -> ScriptOutcome {
    let _ = (draft, code, host);
    todo!("track A")
}

/// The MCP answer for an outcome: the JSON of docs/next/script-tool.md section 3, the last two pictures, isError on failure.
pub fn tool_result(outcome: &ScriptOutcome, revision: u64) -> ToolResult {
    let _ = (outcome, revision);
    todo!("track A")
}
