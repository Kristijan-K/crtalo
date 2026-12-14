//! Script recipes: a validated JavaScript program kept at user level with a small parameter schema, run on any
//! drawing with `script {id, revision, recipe, params}`, or started as a background job by `crtalo.recipes.run`
//! (docs/next/script-workspaces.md, section 8).
//!
//! A script recipe is a user recipe in the Automation panel's folder, in the same file format, with `program` set.
//! Its template is the whole program, never PsychoScript body code with `{{placeholders}}`. A run declares the
//! validated parameters as the global `params` on the program's first line, so the program's own line numbers hold,
//! and every value is a JSON literal rather than raw text. The panel reads the same folder, so it lists these
//! recipes beside its own, and `resolve` builds the same program for them.

use super::{
    ParamDef, ParamKind, RecipeDefinition, RecipeError, RecipeSource, builtin_recipe_ids,
    delete_user_recipe, json_literal, list_user_recipes, load_user_recipe, slug_of_title,
    user_file_of, user_recipes_dir, valid_param_name, validate_definition, validate_params,
};
use crate::canvas_api::script::MAX_SOURCE;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

#[cfg(test)]
use std::sync::{Mutex, PoisonError};

/// The global a program reads its validated parameters from.
pub const PARAMS: &str = "params";
/// The longest name a script recipe may have, in characters.
pub const MAX_NAME: usize = 80;
/// The category a script recipe is listed under in the Automation panel.
pub const CATEGORY: &str = "Scripts";
const MAX_DESCRIPTION: usize = 500;
/// The types a schema entry may name, in the order a refusal lists them.
const TYPES: [&str; 7] = [
    "string", "textarea", "number", "integer", "boolean", "select", "color",
];
/// The keys a schema entry may have. Any other key is refused by name, so a typo cannot pass silently.
const SCHEMA_KEYS: [&str; 6] = ["type", "default", "description", "options", "min", "max"];

#[cfg(test)]
static TEST_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Tests: the folder script recipes are kept in, instead of the user's recipes folder. The service's
/// functions run on other threads too (background jobs, the Rust engine's worker), so this is process-wide;
/// the tests that set it hold one lock between them.
#[cfg(test)]
pub(crate) fn set_test_dir(folder: Option<PathBuf>) {
    *TEST_DIR.lock().unwrap_or_else(PoisonError::into_inner) = folder;
}

/// The folder script recipes are kept in: the Automation panel's recipes folder.
pub fn dir() -> PathBuf {
    #[cfg(test)]
    if let Some(folder) = TEST_DIR
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return folder;
    }
    user_recipes_dir()
}

/// The recipe id a name stands for. A name needs a letter or a digit, so it never takes the panel's fallback id.
pub fn id_of(name: &str) -> Result<String, RecipeError> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME
        || !name.chars().any(|c| c.is_ascii_alphanumeric())
    {
        return Err(RecipeError::invalid(format!(
            "name: needs 1 to {MAX_NAME} characters, with a letter or a digit"
        )));
    }
    Ok(slug_of_title(name))
}

/// The parameters a schema declares, `{name: {type, default, description, options, min, max}}`. Every problem is
/// reported, one per parameter, each naming its path.
pub fn params_of(schema: &Value) -> Result<Vec<ParamDef>, RecipeError> {
    let map = match schema {
        Value::Null => return Ok(Vec::new()),
        Value::Object(map) => map,
        _ => {
            return Err(RecipeError::invalid(
                "params: an object of parameter schemas, keyed by parameter name",
            ));
        }
    };
    let mut params = Vec::new();
    let mut errors = Vec::new();
    for (name, entry) in map {
        match param_of(name, entry) {
            Ok(def) => params.push(def),
            Err(message) => errors.push(message),
        }
    }
    if errors.is_empty() {
        Ok(params)
    } else {
        Err(RecipeError::Invalid(errors))
    }
}

fn kind_of(type_name: &str) -> Option<ParamKind> {
    Some(match type_name {
        "string" => ParamKind::Text,
        "textarea" => ParamKind::Textarea,
        "number" => ParamKind::Number,
        "integer" => ParamKind::Integer,
        "boolean" => ParamKind::Boolean,
        "select" => ParamKind::Select,
        "color" => ParamKind::Color,
        _ => return None,
    })
}

/// The schema name of a parameter kind ("string" for a one-line text).
fn type_of(kind: ParamKind) -> &'static str {
    match kind {
        ParamKind::Text => "string",
        other => other.name(),
    }
}

fn param_of(name: &str, entry: &Value) -> Result<ParamDef, String> {
    if !valid_param_name(name) {
        return Err(format!(
            "params.{name}: not a parameter name (a-z, then letters, digits or _)"
        ));
    }
    let Some(entry) = entry.as_object() else {
        return Err(format!(
            "params.{name}: needs an object with a type and a default"
        ));
    };
    if let Some(key) = entry
        .keys()
        .find(|key| !SCHEMA_KEYS.contains(&key.as_str()))
    {
        return Err(format!(
            "params.{name}.{key}: not a schema key; use {}",
            SCHEMA_KEYS.join(", ")
        ));
    }
    let type_name = entry.get("type").and_then(Value::as_str).ok_or_else(|| {
        format!(
            "params.{name}.type: name the type, one of {}",
            TYPES.join(", ")
        )
    })?;
    let kind = kind_of(type_name).ok_or_else(|| {
        format!(
            "params.{name}.type: {type_name} is not a type; use one of {}",
            TYPES.join(", ")
        )
    })?;
    let default = entry
        .get("default")
        .cloned()
        .ok_or_else(|| format!("params.{name}.default: every parameter needs a default"))?;
    let help = match entry.get("description") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Err(format!("params.{name}.description: text")),
    };
    let options = match entry.get("options") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) if kind == ParamKind::Select => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("params.{name}.options: a list of text"))
            })
            .collect::<Result<Vec<String>, String>>()?,
        Some(_) => return Err(format!("params.{name}.options: only a select has options")),
    };
    let bound = |key: &str| -> Result<Option<f64>, String> {
        match entry.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(_) if !matches!(kind, ParamKind::Number | ParamKind::Integer) => Err(format!(
                "params.{name}.{key}: only a number or an integer has a {key}"
            )),
            Some(value) => value
                .as_f64()
                .filter(|n| n.is_finite())
                .map(Some)
                .ok_or_else(|| format!("params.{name}.{key}: a number")),
        }
    };
    Ok(ParamDef {
        name: name.to_owned(),
        label: name.to_owned(),
        kind,
        default,
        required: false,
        help,
        options,
        min: bound("min")?,
        max: bound("max")?,
        max_length: None,
        max_items: None,
        item_fields: Vec::new(),
    })
}

/// The recipe a save names, validated as a whole: its id, title, description, schema and program.
pub fn definition(
    name: &str,
    code: &str,
    description: &str,
    schema: &Value,
) -> Result<RecipeDefinition, RecipeError> {
    let id = id_of(name)?;
    let description = description.trim();
    if description.chars().count() > MAX_DESCRIPTION {
        return Err(RecipeError::invalid(format!(
            "description: at most {MAX_DESCRIPTION} characters"
        )));
    }
    let def = RecipeDefinition {
        id,
        title: name.trim().to_owned(),
        category: CATEGORY.into(),
        description: description.to_owned(),
        source: RecipeSource::User,
        params: params_of(schema)?,
        template: code.to_owned(),
        thumbnail_svg: None,
        program: true,
    };
    validate_definition(&def)?;
    Ok(def)
}

/// Checks that a save may keep its id: `Ok(false)` when the id is free, `Ok(true)` when it replaces a saved script
/// recipe (only with `replace`). A recipe the Automation panel made is never replaced by a script, whatever
/// `replace` says.
pub fn check_free(dir: &Path, id: &str, replace: bool) -> Result<bool, RecipeError> {
    if !user_file_of(dir, id).exists() {
        return Ok(false);
    }
    match load_user_recipe(dir, id) {
        Ok(existing) if !existing.program => Err(RecipeError::invalid(format!(
            "{id} is a recipe made in the Automation panel; save the script under another name"
        ))),
        Ok(_) if replace => Ok(true),
        Ok(_) => Err(RecipeError::invalid(format!(
            "{id} is already a saved script recipe; pass replace: true to replace it"
        ))),
        Err(_) if replace => Ok(true),
        Err(problem) => Err(RecipeError::invalid(format!(
            "{id} is a saved file that cannot be read ({problem}); pass replace: true to replace it"
        ))),
    }
}

/// The saved script recipe a name stands for. Built-in recipes and the panel's own are not script recipes; they
/// are named as such, so a caller knows where they run.
pub fn saved(dir: &Path, name: &str) -> Result<RecipeDefinition, RecipeError> {
    let id = id_of(name)?;
    if builtin_recipe_ids().contains(&id.as_str()) {
        return Err(RecipeError::invalid(format!(
            "{id} is a built-in recipe; run it from the Automation panel, not as a script recipe"
        )));
    }
    if !user_file_of(dir, &id).exists() {
        return Err(RecipeError::NotFound(id));
    }
    let def = load_user_recipe(dir, &id)?;
    if !def.program {
        return Err(RecipeError::invalid(format!(
            "{id} was made in the Automation panel, not by crtalo.recipes.save; run it from the panel"
        )));
    }
    Ok(def)
}

/// Every script recipe in dir, with a warning for each file that could not be read.
pub fn list(dir: &Path) -> (Vec<RecipeDefinition>, Vec<String>) {
    let (defs, warnings) = list_user_recipes(dir);
    (
        defs.into_iter().filter(|def| def.program).collect(),
        warnings,
    )
}

/// Deletes the saved script recipe a name stands for, and returns it.
pub fn delete(dir: &Path, name: &str) -> Result<RecipeDefinition, RecipeError> {
    let def = saved(dir, name)?;
    delete_user_recipe(dir, &def.id)?;
    Ok(def)
}

/// A script recipe as crtalo.recipes.get answers it: its name, description, parameters in schema form and program.
pub fn describe(def: &RecipeDefinition) -> Value {
    let params: Map<String, Value> = def
        .params
        .iter()
        .map(|p| {
            let mut entry = json!({
                "type": type_of(p.kind),
                "default": p.default,
                "description": p.help,
            });
            if !p.options.is_empty() {
                entry["options"] = json!(p.options);
            }
            if let Some(min) = p.min {
                entry["min"] = json!(min);
            }
            if let Some(max) = p.max {
                entry["max"] = json!(max);
            }
            (p.name.clone(), entry)
        })
        .collect();
    json!({
        "name": def.title,
        "description": def.description,
        "params": params,
        "code": def.template,
    })
}

/// The program a run of a script recipe executes with these parameters: the validated parameters (defaults
/// filled in, unknown and mistyped ones refused) declared as `params` on the program's first line, then the
/// saved program, on that same line so its line numbers are its own.
pub fn program_code(def: &RecipeDefinition, params: &Value) -> Result<String, RecipeError> {
    let normalized = validate_params(def, params)?;
    let code = format!(
        "var {PARAMS} = {}; {}",
        json_literal(&normalized),
        def.template
    );
    if code.chars().count() > MAX_SOURCE {
        return Err(RecipeError::Template(format!(
            "the program with these parameters is longer than {MAX_SOURCE} characters"
        )));
    }
    Ok(code)
}
