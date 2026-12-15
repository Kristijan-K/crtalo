//! crtalo merge OURS THEIRS [--base FILE] [--out FILE] [--take ours|theirs] [--separate] [--json]
//! Exit 0: merged (with --take, every conflict took that side). Exit 1: conflicts are left; nothing is
//! written and the summary lists them. Exit 2: a usage or file error.
use std::io::Write;

use serde_json::{Value, json};

use super::engine::{self, MergeResult, Options, Side};
use crate::scene::Document;

const USAGE: &str = "usage: crtalo merge <ours> <theirs> [--base FILE] [--out FILE] [--take ours|theirs] [--separate] [--json]";

/// The "merge" subcommand. None when the arguments are another command.
pub fn run(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("merge") {
        return None;
    }
    Some(run_with(
        &args[1..],
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ))
}

#[derive(Default)]
struct Args {
    positional: Vec<String>,
    base: Option<String>,
    out: Option<String>,
    take: Option<Side>,
    separate: bool,
    json: bool,
}

fn next_value<'a>(it: &mut impl Iterator<Item = &'a String>, flag: &str) -> Result<String, String> {
    it.next()
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--base" => a.base = Some(next_value(&mut it, "--base")?),
            "--out" => a.out = Some(next_value(&mut it, "--out")?),
            "--take" => {
                a.take = Some(match next_value(&mut it, "--take")?.as_str() {
                    "ours" => Side::Ours,
                    "theirs" => Side::Theirs,
                    other => return Err(format!("--take takes ours or theirs, not {other}")),
                })
            }
            "--separate" => a.separate = true,
            "--json" => a.json = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            _ => a.positional.push(arg.clone()),
        }
    }
    if a.positional.len() != 2 {
        return Err("give two drawings: ours, then theirs".into());
    }
    Ok(a)
}

fn load(path: &str) -> Result<Document, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let doc: Document =
        serde_json::from_str(&text).map_err(|e| format!("{path}: not a drawing ({e})"))?;
    doc.validate().map_err(|e| format!("{path}: {e}"))?;
    Ok(doc)
}

fn summary(result: &MergeResult, status: &str) -> Value {
    let hunks: Vec<Value> = result
        .hunks
        .iter()
        .map(|h| {
            json!({
                "id": h.id,
                "kind": h.kind,
                "reason": h.reason,
                "ids": h.ids,
                "fields": h.fields,
                "area": h.area,
            })
        })
        .collect();
    json!({
        "kind": result.kind,
        "status": status,
        "applied": result.applied,
        "hunks": hunks,
        "assets_needed": result.assets_needed,
        "assets_copied": result.assets_copied,
    })
}

fn describe(result: &MergeResult, status: &str) -> String {
    let conflicts = result
        .hunks
        .iter()
        .filter(|h| h.kind == engine::HunkKind::Conflict)
        .count();
    let overlaps = result.hunks.len() - conflicts;
    let mut text = format!(
        "merge: {}\n{} change(s) from theirs apply\n{} conflict(s), {} overlap(s)\n",
        result.kind.name(),
        result.applied.len(),
        conflicts,
        overlaps
    );
    for h in &result.hunks {
        text.push_str(&format!(
            "  hunk {} {} ({}) ids: {}\n",
            h.id,
            match h.kind {
                engine::HunkKind::Conflict => "conflict",
                engine::HunkKind::Overlap => "overlap",
            },
            h.reason,
            h.ids.join(", ")
        ));
    }
    if !result.assets_needed.is_empty() {
        let missing: Vec<&String> = result
            .assets_needed
            .iter()
            .filter(|a| !result.assets_copied.contains(a))
            .collect();
        if !missing.is_empty() {
            text.push_str(&format!(
                "pictures theirs uses that are not in the file: {}\n",
                missing
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    text.push_str(&format!("status: {status}\n"));
    text
}

/// Runs the command with the given arguments (after "merge"), writing to the given streams.
pub fn run_with(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let parsed = match parse(args) {
        Ok(p) => p,
        Err(e) => {
            let _ = writeln!(err, "crtalo merge: {e}\n{USAGE}");
            return 2;
        }
    };
    let loaded = (|| -> Result<(Document, Document, Option<Document>), String> {
        let ours = load(&parsed.positional[0])?;
        let theirs = load(&parsed.positional[1])?;
        let base = match parsed.base.as_deref() {
            Some(path) => Some(load(path)?),
            None => None,
        };
        Ok((ours, theirs, base))
    })();
    let (ours, theirs, base) = match loaded {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "crtalo merge: {e}");
            return 2;
        }
    };

    let result = engine::merge_with(
        &ours,
        &theirs,
        base.as_ref(),
        Options {
            separate: parsed.separate,
        },
    );
    let open = result.open_conflicts();
    let (status, code, merged) = match parsed.take {
        Some(side) => {
            let status = match side {
                Side::Ours => "resolved: every conflict kept ours",
                Side::Theirs => "resolved: every conflict took theirs",
            };
            let text = describe(&result, status);
            let doc = engine::finish(result.clone(), side);
            (status, 0, Some((doc, text, summary(&result, status))))
        }
        None if open > 0 => {
            let status = "conflicts left: nothing written";
            (status, 1, None)
        }
        None => {
            let status = "merged";
            let text = describe(&result, status);
            let doc = engine::finish(result.clone(), Side::Ours);
            (status, 0, Some((doc, text, summary(&result, status))))
        }
    };
    let (text, value) = match &merged {
        Some((_, text, value)) => (text.clone(), value.clone()),
        None => (describe(&result, status), summary(&result, status)),
    };
    if let Some((doc, _, _)) = &merged {
        if let Err(e) = doc.validate() {
            let _ = writeln!(err, "crtalo merge: the merged drawing is not valid: {e}");
            return 2;
        }
        if let Some(path) = &parsed.out {
            let mut json = match serde_json::to_string_pretty(doc) {
                Ok(j) => j,
                Err(e) => {
                    let _ = writeln!(err, "crtalo merge: {e}");
                    return 2;
                }
            };
            json.push('\n');
            if let Err(e) = std::fs::write(path, json) {
                let _ = writeln!(err, "crtalo merge: {path}: {e}");
                return 2;
            }
        }
    }
    if parsed.json {
        let _ = writeln!(
            out,
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
    } else {
        let _ = write!(out, "{text}");
    }
    code
}
