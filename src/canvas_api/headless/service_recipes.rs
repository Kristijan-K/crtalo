//! Script recipes in the service (docs/next/script-workspaces.md, section 8): `crtalo.recipes.save`, `list`, `get`,
//! `delete` and `run`, and the `recipe` and `params` arguments of `script`, which run a saved recipe's program on a
//! drawing. The model and the store are in recipes/program.rs; this module checks and runs.
//!
//! A saved recipe is validated before it is kept: its program must parse and compile on the engine a run would use
//! (script::check_syntax), and, when a drawing is given as `test`, it must run there as a preview that changes
//! nothing and succeeds. A refusal names what failed and saves nothing.

use super::super::Service;
use super::dispatch::drawing_call;
use super::persistence::{failure, result};
use super::script_tx;
use super::service_jobs;
use crate::canvas_api::{script, script_service};
use crate::recipes::{RecipeDefinition, program};
use serde_json::{Map, Value, json};

/// The arguments `crtalo.recipes.save` takes; any other key is refused by name.
const SAVE_KEYS: [&str; 6] = ["name", "code", "description", "params", "test", "replace"];

/// `script {recipe, params}`: replaces the recipe with its saved program, with the validated parameters declared as
/// `params`, and drops `recipe` and `params`, so what is left runs as any drawing run does. A recipe given with
/// `code`, `params` given without a recipe, a name that is not a saved script recipe, and a parameter that is
/// unknown or mistyped are each refused by name, before anything runs.
pub(super) fn expand(rest: Value) -> Result<Value, Value> {
    let recipe = rest.get("recipe").filter(|value| !value.is_null());
    let Some(recipe) = recipe else {
        if rest.get("params").is_some_and(|value| !value.is_null()) {
            return Err(failure(
                "params goes with recipe: name a saved script recipe to give its parameters, or drop params",
            ));
        }
        return Ok(rest);
    };
    let Some(name) = recipe.as_str() else {
        return Err(failure(
            "recipe is the name of a saved script recipe, as text",
        ));
    };
    if rest.get("code").is_some_and(|value| !value.is_null()) {
        return Err(failure(
            "give recipe or code, not both: a recipe runs its own saved program",
        ));
    }
    let def = program::saved(&program::dir(), name).map_err(|e| failure(e.to_string()))?;
    let params = rest.get("params").cloned().unwrap_or(Value::Null);
    let code = program::program_code(&def, &params).map_err(|e| failure(e.to_string()))?;
    let mut map: Map<String, Value> = rest.as_object().cloned().unwrap_or_default();
    map.remove("recipe");
    map.remove("params");
    map.insert("code".into(), Value::String(code));
    Ok(Value::Object(map))
}

/// `crtalo.recipes.save({name, code, description, params, test, replace})`: validates a script recipe and keeps it.
/// Answers the saved recipe's name, id and parameters, whether it replaced one, the engine that checked it, and the
/// test drawing's result when one was given.
pub(super) fn save(s: &Service, args: &Value, client: &str) -> Result<Value, String> {
    let map = service_jobs::object(args, "recipes.save")?;
    if let Some(key) = map.keys().find(|key| !SAVE_KEYS.contains(&key.as_str())) {
        return Err(format!(
            "crtalo.recipes.save: {key} is not an argument; use {}",
            SAVE_KEYS.join(", ")
        ));
    }
    let name = text_of(map, "name", "recipes.save")?;
    let code = text_of(map, "code", "recipes.save")?;
    let description = optional_text(map, "description")?;
    let replace = optional_bool(map, "replace")?;
    let schema = map.get("params").cloned().unwrap_or(Value::Null);
    let def =
        program::definition(&name, &code, &description, &schema).map_err(|e| e.to_string())?;
    let dir = program::dir();
    let replacing = program::check_free(&dir, &def.id, replace).map_err(|e| e.to_string())?;

    // The program as a run would execute it with its defaults: the same text the check parses and a test runs.
    let runnable = program::program_code(&def, &json!({})).map_err(|e| e.to_string())?;
    let engine = script::effective_engine();
    script::check_syntax(&runnable).map_err(|message| {
        format!(
            "the program does not parse on the {engine} engine, so nothing was saved: {message}"
        )
    })?;
    let tested = match map.get("test") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(test_on(s, id, &runnable, client)?),
        Some(_) => {
            return Err(
                "crtalo.recipes.save: test is the id of a drawing to test on, as text".to_owned(),
            );
        }
    };

    crate::recipes::save_user_recipe(&dir, &def).map_err(|e| e.to_string())?;
    Ok(json!({
        "name": def.title,
        "id": def.id,
        "params": def.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        "saved": true,
        "replaced": replacing,
        "engine": engine,
        "tested": tested,
    }))
}

/// Runs the program on a drawing as a preview, so nothing is saved: it must succeed, or the save is refused. The
/// preview's token is discarded at once, so it holds no slot among the drawing's previews.
fn test_on(s: &Service, id: &str, code: &str, client: &str) -> Result<Value, String> {
    let revision = drawing_revision(s, id)?;
    let args = json!({
        "id": id,
        "revision": revision,
        "code": code,
        "preview": true,
        "on_error": "rollback",
    });
    let reply = match script_tx::script_call(s, &args, client) {
        Ok(reply) | Err(reply) => reply,
    };
    let answer = script_service::payload(reply).map_err(|message| {
        format!("the test run on {id} failed, so nothing was saved: {message}")
    })?;
    if answer.get("ok") == Some(&Value::Bool(false)) {
        return Err(format!(
            "the test run on {id} failed, so nothing was saved: {answer}"
        ));
    }
    if let Some(token) = answer.get("preview_token").and_then(Value::as_str) {
        // Nothing is applied. A token that cannot be discarded expires on its own, so a failure here is not a
        // reason to refuse the save.
        let _ = super::preview::apply_preview_call(
            s,
            &json!({"id": id, "preview_token": token, "discard": true}),
        );
    }
    Ok(json!({"id": id, "revision": revision, "ok": true}))
}

/// The drawing's current revision, which a test run must name.
fn drawing_revision(s: &Service, id: &str) -> Result<u64, String> {
    let reply = result(drawing_call(s, "get_state", &json!({"id": id})));
    script_service::payload(reply)?
        .get("revision")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("the test drawing {id} has no revision to test on"))
}

/// `crtalo.recipes.list()`: the saved script recipes, by name, with their parameter names, and a warning for each
/// saved file that could not be read.
pub(super) fn list(args: &Value) -> Result<Value, String> {
    no_arguments(args, "recipes.list")?;
    let (defs, warnings) = program::list(&program::dir());
    let recipes: Vec<Value> = defs
        .iter()
        .map(|def| {
            json!({
                "name": def.title,
                "description": def.description,
                "params": def.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({"recipes": recipes, "warnings": warnings}))
}

/// `crtalo.recipes.get(name)`: one saved script recipe, with its parameters in schema form and its program.
pub(super) fn get(args: &Value) -> Result<Value, String> {
    let name = name_of(args, "recipes.get")?;
    let def = program::saved(&program::dir(), &name).map_err(|e| e.to_string())?;
    Ok(program::describe(&def))
}

/// `crtalo.recipes.delete(name)`: removes one saved script recipe. Built-in recipes and the panel's are not deleted here.
pub(super) fn delete(args: &Value) -> Result<Value, String> {
    let name = name_of(args, "recipes.delete")?;
    let def: RecipeDefinition =
        program::delete(&program::dir(), &name).map_err(|e| e.to_string())?;
    Ok(json!({"name": def.title, "deleted": true}))
}

/// `crtalo.recipes.run({id, revision, name, params, ...})`: starts a saved recipe as a background job on the drawing,
/// answered as `{job, status}`, like `crtalo.jobs.script`. Every other argument goes on to `script` unchanged.
pub(super) fn run(s: &Service, args: &Value, client: &str) -> Result<Value, String> {
    let mut map = service_jobs::object(args, "recipes.run")?.clone();
    let name = match map.remove("name") {
        Some(Value::String(name)) => name,
        _ => {
            return Err(
                "crtalo.recipes.run needs the recipe's name, as text: {id, revision, name, params}"
                    .to_owned(),
            );
        }
    };
    map.insert("recipe".into(), json!(name));
    service_jobs::start_background(s, map, "recipes.run", client)
}

/// A required text argument of a service function.
fn text_of(map: &Map<String, Value>, key: &str, name: &str) -> Result<String, String> {
    match map.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
        _ => Err(format!("crtalo.{name} needs {key}, as text")),
    }
}

fn optional_text(map: &Map<String, Value>, key: &str) -> Result<String, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("{key} is text")),
    }
}

fn optional_bool(map: &Map<String, Value>, key: &str) -> Result<bool, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(format!("{key} is true or false")),
    }
}

/// The name a function takes: the text itself, or `{name}`.
fn name_of(args: &Value, name: &str) -> Result<String, String> {
    let text = match args {
        Value::String(text) => Some(text.as_str()),
        Value::Object(map) => map.get("name").and_then(Value::as_str),
        _ => None,
    };
    text.map(str::to_owned)
        .ok_or_else(|| format!("crtalo.{name} takes the recipe's name, as text or as {{name}}"))
}

fn no_arguments(args: &Value, name: &str) -> Result<(), String> {
    match args.as_object() {
        Some(map) if !map.is_empty() => Err(format!("crtalo.{name} takes no arguments")),
        _ => Ok(()),
    }
}
