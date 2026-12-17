//! Styles in the headless service (docs/next/styles.md section 4): `crtalo.styles.compile`. The store and the rules
//! pass are in styles.rs and styles/rules.rs; this module checks the arguments and answers. `crtalo.style`,
//! `crtalo.styles.list` and the `style` argument of `crtalo.open` are in script_service.rs and service_calls.rs.
use crate::styles;
use serde_json::{Value, json};

/// `crtalo.styles.compile({slug, ai})`: compiles a person's style. The rules pass always runs and writes style.md.
/// `ai` is accepted and ignored until the AI pass exists (docs/next/styles.md 3.2).
pub(super) fn compile(args: &Value) -> Result<Value, String> {
    let map = args
        .as_object()
        .ok_or("crtalo.styles.compile takes {slug, ai}")?;
    if let Some(key) = map.keys().find(|key| *key != "slug" && *key != "ai") {
        return Err(format!(
            "crtalo.styles.compile does not take {key}: it takes {{slug, ai}}"
        ));
    }
    let slug = map.get("slug").and_then(Value::as_str).ok_or(
        "crtalo.styles.compile needs a slug: the style's slug, as crtalo.styles.list names it",
    )?;
    if map.get("ai").is_some_and(|ai| !ai.is_boolean()) {
        return Err("ai is true or false".into());
    }
    let compiled = styles::compile(slug)?;
    // AI pass: docs/next/styles.md 3.2 starts here, once the rules pass is written: a background job on the service's
    // AI client that reads the board and the rules pass, and replaces style.md with its card (write_markdown, by "ai").
    Ok(json!({"slug": compiled.slug, "by": compiled.by, "bytes": compiled.bytes}))
}
