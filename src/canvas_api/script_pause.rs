//! `crtalo.ask`: a run pauses to ask the model, and continues from the answer (docs/next/script-workspaces.md
//! section 7).
//!
//! This module holds what the engine and the service share: the request a program makes (checked and bounded),
//! the state a paused run carries in and out of the engine, the build that wrote that state, the run id, and the
//! crop pictures a waiting answer shows. Where a paused draft waits, how it is resumed, cancelled and expired is in
//! `headless/pause.rs`. Both engines pause: the TypeScript one in script_ts.rs, the Rust one in script_rust_pause.rs.
use super::script::{Context, Progress};
use super::script_checks::{MAX_HANDOFF_CROPS, bounded_list, clip, handoff_crops};
use super::{Draft, Host, Picture};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// Paused runs one drawing may hold at once. A pause past this is refused (resume or cancel one first).
pub(crate) const MAX_PAUSED: usize = 8;
/// A paused run's time to live, by default and at most, in minutes. Each resume starts it again at the next pause.
pub(crate) const DEFAULT_TTL_MINUTES: u64 = 30;
pub(crate) const MAX_TTL_MINUTES: u64 = 24 * 60;
/// The most bytes one saved state may hold. The engine refuses a larger save, and the run fails.
pub(crate) const MAX_SNAPSHOT_BYTES: usize = 16 << 20;
/// The longest question a waiting answer carries.
const MAX_QUESTION_CHARS: usize = 1_000;
/// Run ids start with this, then the drawing's id, so a run finds its drawing from its id alone.
const RUN_PREFIX: &str = "r_";

/// Why a run that cannot pause refuses `crtalo.ask`.
pub(crate) const REFUSED: &str = "crtalo.ask pauses a drawing run on a headless drawing: a script on it, a workspace run or a background run. It is refused in a service-level run, in an editor or open-window run, in a preview, in a run that names a stale revision, and where the drawing already holds the most paused runs (8).";

/// Why a run refuses the error pause of `on_error: "pause"`.
pub(crate) const ERROR_REFUSED: &str = "on_error pause waits at an uncaught error only in a drawing, workspace or background run that can pause; it is refused here.";

/// A run's continuation: its saved state, the call that paused it, and what that call returns now.
#[derive(Clone, Debug, Default)]
pub struct Resume {
    pub state: Vec<u8>,
    pub call: String,
    pub answer: Value,
}

/// A run that paused at `crtalo.ask`: its saved state, the call it stopped in, the request it made and the memory
/// it held. `pictures` are the crops of the request, rendered when the run stopped.
#[derive(Clone, Debug, Default)]
pub struct Paused {
    /// `ask` for `crtalo.ask`, `error` for an uncaught error under `on_error: "pause"`.
    pub kind: String,
    pub state: Vec<u8>,
    pub call: String,
    pub ask: Value,
    pub memory: Map<String, Value>,
    pub pictures: Vec<Picture>,
    /// The error when that is why the run waits (`{kind, message, location?}`).
    pub error: Option<Value>,
    /// The tool call that ended the run uncaught, when the error was a tool call's.
    pub failed_call: Option<Value>,
    /// Whether the run was started with `on_error: "pause"`, so later uncaught errors pause again after a resume.
    pub error_pause: bool,
}

/// The request a program makes with `crtalo.ask(args)`, checked and bounded: a question (required), crops (as
/// handoff takes them), findings, options and ttl_minutes. The answer is refused by name when a field is wrong,
/// and nothing pauses then.
pub(crate) fn request(args: &Value) -> Result<Value, String> {
    let question = args
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or("crtalo.ask: give the question the model must answer, as question")?;
    let ttl_minutes = match args.get("ttl_minutes") {
        None | Some(Value::Null) => DEFAULT_TTL_MINUTES,
        Some(value) => value
            .as_u64()
            .filter(|minutes| (1..=MAX_TTL_MINUTES).contains(minutes))
            .ok_or_else(|| {
                format!(
                    "crtalo.ask: ttl_minutes must be a whole number from 1 to {MAX_TTL_MINUTES}"
                )
            })?,
    };
    let crops = handoff_crops(args)?;
    let (findings, _) = bounded_list(args.get("findings"));
    let (options, _) = bounded_list(args.get("options"));
    Ok(json!({
        "question": clip(question, MAX_QUESTION_CHARS),
        "crops": crops,
        "findings": findings,
        "options": options,
        "ttl_minutes": ttl_minutes,
    }))
}

/// The answer to a run's `ask` message: `{pause: true}` and the request it made, when the run may pause; otherwise
/// the refusal, which the program sees as a catchable error at its `await`.
pub(crate) fn decide(context: &Context, args: &Value) -> Result<Value, String> {
    if !context.pausable {
        return Err(REFUSED.into());
    }
    request(args)
}

/// The error object the hidden error hook sends: name, message and stack from the program's catch.
pub(crate) fn decode_error(args: &Value) -> Value {
    let name = args.get("name").and_then(Value::as_str).unwrap_or("Error");
    let message = args
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the script failed");
    let stack = args.get("stack").and_then(Value::as_str).unwrap_or("");
    let location = stack.find("<program>:").and_then(|at| {
        let rest = &stack[at + "<program>:".len()..];
        let line_end = rest.find(|c: char| !c.is_ascii_digit())?;
        let line: u32 = rest[..line_end].parse().ok()?;
        let rest = rest[line_end..].strip_prefix(':')?;
        let col_end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let column: u32 = rest[..col_end].parse().ok()?;
        Some(json!({"line": line, "column": column}))
    });
    let text = if message.contains(name) {
        message.to_owned()
    } else {
        format!("{name}: {message}")
    };
    let mut error = json!({"kind": "ExecutionFailure", "message": text});
    if let Some(location) = location {
        error["location"] = location;
    }
    error
}

/// Whether this run may pause on an uncaught error, and the error object it pauses with.
pub(crate) fn decide_error(context: &Context, args: &Value) -> Result<Value, String> {
    if !context.pausable || !context.error_pause {
        return Err(ERROR_REFUSED.into());
    }
    Ok(decode_error(args))
}

/// The build a saved state was written by, as `engine:build`: the TypeScript engine's bundle (which carries its
/// psychoscript), or for the Rust engine the crate version and the crtalo commit. A paused run is refused once this
/// changes (an update), since its state cannot be resumed by another build, and a state written by one engine is
/// refused by name on the other (headless/pause.rs).
pub(crate) fn pin_of(engine: &str) -> String {
    match engine {
        "rust" => format!(
            "rust:psychoscript {}:crtalo {}:{}",
            super::script::RUST_ENGINE_VERSION,
            crate::version::VERSION,
            crate::version::COMMIT
        ),
        _ => format!("ts:{}", super::script_ts::engine_pin()),
    }
}

/// The engine a pin names: "ts" or "rust".
pub(crate) fn engine_of(pin: &str) -> &str {
    pin.split_once(':').map_or(pin, |(engine, _)| engine)
}

/// A new run id for a drawing: `r_<drawing>-<12 hex>`.
pub(crate) fn run_id(drawing: &str) -> String {
    format!(
        "{RUN_PREFIX}{drawing}-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    )
}

/// Whether text has the form of a run id.
pub(crate) fn is_run(text: &str) -> bool {
    text.starts_with(RUN_PREFIX)
}

/// The drawing a run id belongs to, when the id has the form `run_id` gives.
pub(crate) fn drawing_of_run(run: &str) -> Option<&str> {
    let rest = run.strip_prefix(RUN_PREFIX)?;
    let (drawing, tail) = rest.split_at_checked(32)?;
    let hex = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit());
    let tail = tail.strip_prefix('-')?;
    (hex(drawing) && tail.len() == 12 && hex(tail)).then_some(drawing)
}

/// The pictures of a request's crops, rendered as `look` renders them (at most `MAX_HANDOFF_CROPS`). The request
/// records how many were rendered, omitted and failed, so the answer can say so.
pub(super) fn render_crops(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    ask: &mut Value,
) -> Vec<Picture> {
    let crops: Vec<Value> = ask["crops"].as_array().cloned().unwrap_or_default();
    let omitted = crops.len().saturating_sub(MAX_HANDOFF_CROPS);
    let mut pictures = Vec::new();
    let mut errors = Vec::new();
    for crop in crops.iter().take(MAX_HANDOFF_CROPS) {
        let before = progress.pictures.len() + progress.pictures_dropped;
        match progress.tool(draft, host, "look", &json!({"crop": crop})) {
            Ok(_) => {
                // A look adds its picture last; it counts only if one was added.
                if progress.pictures.len() + progress.pictures_dropped > before
                    && let Some(picture) = progress.pictures.last()
                {
                    pictures.push(picture.clone());
                }
            }
            Err(error) => errors.push(json!(error)),
        }
    }
    ask["crops_rendered"] = json!(pictures.len());
    ask["crops_omitted"] = json!(omitted);
    ask["crop_errors"] = json!(errors);
    pictures
}

/// The paused run the engine's `suspended` line describes, with the request its `ask` or `error_pause` message
/// carried (kind "ask" or "error").
pub(super) fn paused_from(
    message: &Value,
    pending: Option<(String, Value)>,
) -> Result<Paused, String> {
    let (kind, body) = pending.ok_or("the script engine paused a run without an ask or error")?;
    let state = STANDARD
        .decode(message["state"].as_str().unwrap_or_default())
        .map_err(|_| "the script engine sent a saved state that is not base64".to_owned())?;
    let call = message["call"]
        .as_str()
        .ok_or("the script engine paused a run without its call")?
        .to_owned();
    let memory = match &message["memory"] {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };
    let error = (kind == "error").then_some(body.clone());
    Ok(Paused {
        kind,
        state,
        call,
        ask: if error.is_some() { json!({}) } else { body },
        memory,
        pictures: Vec::new(),
        error,
        failed_call: None,
        error_pause: false,
    })
}

/// The `resume` part of a run message: the saved state and the call it continues, with its answer.
pub(super) fn resume_message(resume: &Resume) -> Value {
    json!({
        "state": STANDARD.encode(&resume.state),
        "key": resume.call,
        "answer": resume.answer,
    })
}

/// Hex digest of bytes, for the build pin.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_id_names_its_drawing() {
        let drawing = "0123456789abcdef0123456789abcdef";
        let run = run_id(drawing);
        assert!(is_run(&run));
        assert_eq!(drawing_of_run(&run), Some(drawing));
        assert_eq!(drawing_of_run("r_nothex-000000000000"), None);
        assert_eq!(drawing_of_run("w_0123"), None);
    }

    #[test]
    fn a_request_needs_a_question_and_a_sane_ttl() {
        assert!(request(&json!({})).is_err());
        assert!(request(&json!({"question": "   "})).is_err());
        let ok = request(&json!({"question": "Which?", "ttl_minutes": 5})).unwrap();
        assert_eq!(ok["question"], "Which?");
        assert_eq!(ok["ttl_minutes"], 5);
        let default = request(&json!({"question": "Which?"})).unwrap();
        assert_eq!(default["ttl_minutes"], DEFAULT_TTL_MINUTES);
        assert!(request(&json!({"question": "x", "ttl_minutes": 0})).is_err());
        assert!(request(&json!({"question": "x", "ttl_minutes": MAX_TTL_MINUTES + 1})).is_err());
    }

    #[test]
    fn a_context_that_cannot_pause_refuses_by_name() {
        let refused = decide(&Context::default(), &json!({"question": "x"})).unwrap_err();
        assert!(refused.starts_with("crtalo.ask pauses a drawing run"));
        let pausing = Context {
            pausable: true,
            ..Context::default()
        };
        assert!(decide(&pausing, &json!({"question": "x"})).is_ok());
    }
}
