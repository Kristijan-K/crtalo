//! Script transactions: one program, one save. The journal written before a save ties
//! a script's sidecars (library, memory, session) to the drawing revision they belong
//! to, so recovery after a crash never mixes the old drawing with the new sidecars.
//! The caller holds the drawing lock for the whole run.

use super::super::Service;
use super::dispatch::split_id;
use super::persistence::{
    commit, dir, document_path, drawing_host, failure, load, write_preview, write_review,
};
use crate::canvas_api::script;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};
/// The `script` tool: one program, one transaction, one save. Off unless CRTALO_SCRIPT is on (docs/next/script-tool.md).
pub(super) fn script_call(s: &Service, args: &Value) -> Result<Value, Value> {
    let (id, rest) = split_id(args)?;
    let window = s
        .live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .get(&id)
        .cloned();
    if window.is_some() {
        return Err(failure(
            "script works on headless drawings; this one is open in a window, so use the normal tools",
        ));
    }
    if rest.get("revision").is_none_or(Value::is_null) {
        return Err(failure(
            "revision is required for edits; use the revision returned by canvas_open or the last edit",
        ));
    }
    // A fresh session drops the top-level declarations kept from earlier runs.
    // A failing run keeps what it did before the error unless it asks to be all or nothing.
    let keep = match rest.get("on_error") {
        None | Some(Value::Null) => true,
        Some(Value::String(mode)) if mode == "keep" => true,
        Some(Value::String(mode)) if mode == "rollback" => false,
        Some(_) => return Err(failure("on_error must be keep or rollback")),
    };
    let reset = match rest.get("reset") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(failure("reset must be true or false")),
    };
    // A library given here replaces the drawing's; "" clears it. With a library, code may be left out.
    let library = match rest.get("library") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.chars().count() <= script::MAX_LIBRARY => {
            Some(text.clone())
        }
        Some(Value::String(_)) => {
            return Err(failure(format!(
                "library is longer than {} characters",
                script::MAX_LIBRARY
            )));
        }
        Some(_) => return Err(failure("library must be a string of JavaScript")),
    };
    let code = match rest.get("code") {
        Some(Value::String(code)) => code.as_str(),
        None | Some(Value::Null) if library.is_some() => "",
        _ => {
            return Err(failure(
                "code is required: the JavaScript program to run, as a string",
            ));
        }
    };
    if code.chars().count() > script::MAX_SOURCE {
        return Err(failure(format!(
            "code is longer than {} characters",
            script::MAX_SOURCE
        )));
    }
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (mut draft, mut job, dir, before) = load(s, &id).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait for its job to finish"));
    }
    let expected = rest["revision"].clone();
    if expected
        .as_u64()
        .or_else(|| expected.as_str().and_then(|v| v.parse::<u64>().ok()))
        != Some(draft.revision)
    {
        return Err(failure(format!(
            "The drawing is at revision {}, not {expected}: it changed since you last saw it. Look again, then repeat the call with the new revision.",
            draft.revision
        )));
    }
    let revision = draft.revision;
    let mut host = drawing_host(&dir, &draft.assets);
    host.files = true;
    let saved = script_context(&dir).map_err(failure)?;
    let context = script::Context {
        library: library.clone().unwrap_or_else(|| saved.library.clone()),
        memory: saved.memory.clone(),
        session: saved.session.clone(),
        reset,
        library_given: library.is_some(),
        key: id.clone(),
        keep,
    };
    // A failed run has put the draft back, unless it kept what it did (on_error "keep"); then that is saved.
    let outcome = script::run_in(&mut draft, code, &context, &mut host);
    if outcome.ok || outcome.kept {
        // Write the intent before changing either the drawing or its sidecars.
        // Recovery uses the checked drawing revision to choose the old or new
        // checkpoint, so a failed write or service restart cannot mix them.
        let next = script::Context {
            library: library.clone().unwrap_or_else(|| saved.library.clone()),
            memory: outcome.memory.clone(),
            // A Rust run cannot update a TS session: discard it rather than
            // later restoring declarations from before the Rust run.
            session: outcome.session.clone(),
            ..script::Context::default()
        };
        if next
            .session
            .as_ref()
            .is_some_and(|s| s.len() as u64 > SESSION_LIMIT)
        {
            return Err(failure(
                "The script session exceeds the 64 MiB limit; nothing was saved",
            ));
        }
        let journal = ScriptJournal {
            before_revision: revision,
            after_revision: draft.revision,
            before: ScriptCheckpoint::from_context(&saved),
            after: ScriptCheckpoint::from_context(&next),
        };
        let bytes = serde_json::to_vec(&journal).map_err(|e| failure(e.to_string()))?;
        crate::persistence::atomic_write(&dir.join(SCRIPT_JOURNAL), &bytes).map_err(failure)?;
        if revision != draft.revision {
            commit(s, &dir, &mut job, &draft, &before)?;
        }
        recover_script_journal(&dir, draft.revision).map_err(failure)?;
        if !outcome.pictures.is_empty() {
            write_review(&dir, &draft)?;
        }
        if let Some(picture) = outcome.pictures.last()
            && picture.mime == "image/png"
        {
            write_preview(s, &dir, &id, &mut job, picture)?;
        }
    }
    let mut answer = script::tool_result(&outcome, draft.revision);
    answer.value["engine"] = json!(outcome.engine);
    if let Some(note) = &outcome.note {
        answer.value["note"] = json!(note);
    }
    if outcome.session.is_some() {
        answer.value["session"] = json!(true);
    }
    if outcome.ok {
        let kept = library.unwrap_or(saved.library);
        if !kept.is_empty() {
            answer.value["library_lines"] = json!(kept.lines().count());
        }
        if !outcome.memory.is_empty() {
            let keys: Vec<&String> = outcome.memory.keys().take(100).collect();
            answer.value["memory_keys"] = json!(keys);
        }
    }
    Ok(answer.to_mcp())
}

/// Where a drawing keeps its script library and memory, beside its record.
pub(super) const SCRIPT_LIBRARY: &str = "script-library.js";
pub(super) const SCRIPT_MEMORY: &str = "script-memory.json";
/// The TypeScript engine's session, raw bytes; written on success or a kept checkpoint.
pub(super) const SCRIPT_SESSION: &str = "script-session.bin";
pub(super) const SCRIPT_JOURNAL: &str = "script-transaction.json";
/// The most a session may be when it is read back.
const SESSION_LIMIT: u64 = 64 << 20;

#[derive(Serialize, Deserialize)]
pub(super) struct ScriptCheckpoint {
    pub(super) library: String,
    pub(super) memory: serde_json::Map<String, Value>,
    pub(super) session: Option<String>,
}

impl ScriptCheckpoint {
    fn from_context(context: &script::Context) -> Self {
        Self {
            library: context.library.clone(),
            memory: context.memory.clone(),
            session: context.session.as_ref().map(|bytes| STANDARD.encode(bytes)),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct ScriptJournal {
    pub(super) before_revision: u64,
    pub(super) after_revision: u64,
    pub(super) before: ScriptCheckpoint,
    pub(super) after: ScriptCheckpoint,
}

/// Recover a transaction idempotently; keep the journal if any write fails.
pub(super) fn recover_script_journal(dir: &Path, revision: u64) -> Result<(), String> {
    let path = dir.join(SCRIPT_JOURNAL);
    let Some(bytes) = crate::persistence::read_regular_bounded(&path, 192 << 20)? else {
        return Ok(());
    };
    let journal: ScriptJournal = serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "Invalid script transaction; preserve {}: {e}",
            path.display()
        )
    })?;
    let chosen = if revision == journal.after_revision {
        &journal.after
    } else if revision == journal.before_revision {
        &journal.before
    } else {
        return Err(format!(
            "Script transaction does not match drawing revision {revision}; preserve {} for recovery",
            path.display()
        ));
    };
    let session = chosen
        .session
        .as_ref()
        .map(|text| {
            STANDARD
                .decode(text)
                .map_err(|e| format!("Invalid script session in transaction: {e}"))
        })
        .transpose()?;
    if session
        .as_ref()
        .is_some_and(|s| s.len() as u64 > SESSION_LIMIT)
    {
        return Err("Script session in transaction exceeds the limit".into());
    }
    let memory = serde_json::to_vec(&chosen.memory).map_err(|e| e.to_string())?;
    fn write_or_remove(path: &Path, value: Option<&[u8]>) -> Result<(), String> {
        match value {
            Some(bytes) => crate::persistence::atomic_write(path, bytes),
            None => match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("Cannot remove {}: {e}", path.display())),
            },
        }
    }
    write_or_remove(
        &dir.join(SCRIPT_LIBRARY),
        (!chosen.library.is_empty()).then_some(chosen.library.as_bytes()),
    )?;
    write_or_remove(&dir.join(SCRIPT_MEMORY), Some(&memory))?;
    write_or_remove(&dir.join(SCRIPT_SESSION), session.as_deref())?;
    fs::remove_file(&path)
        .map_err(|e| format!("Cannot clear script transaction {}: {e}", path.display()))?;
    crate::persistence::sync_recovery_directory(dir)?;
    Ok(())
}

/// The library and memory a drawing kept from earlier scripts; empty when none.
pub(super) fn script_context(dir: &Path) -> Result<script::Context, String> {
    let read = |name: &str| crate::persistence::read_regular_bounded(&dir.join(name), 1 << 20);
    Ok(script::Context {
        library: read(SCRIPT_LIBRARY)?
            .map(String::from_utf8)
            .transpose()
            .map_err(|e| format!("Invalid script library: {e}"))?
            .unwrap_or_default(),
        memory: read(SCRIPT_MEMORY)?
            .map(|b| serde_json::from_slice(&b))
            .transpose()
            .map_err(|e| format!("Invalid script memory: {e}"))?
            .unwrap_or_default(),
        session: crate::persistence::read_regular_bounded(
            &dir.join(SCRIPT_SESSION),
            SESSION_LIMIT,
        )?,
        ..script::Context::default()
    })
}
