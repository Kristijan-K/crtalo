//! The recipes subcommand: list, inspect, resolve and store recipes from the
//! terminal. It never runs a template; resolve only prints the generated
//! program, and import only validates and saves a recipe file.

use super::{
    Placement, RecipeDefinition, RecipeError, catalog, defaults, find_recipe, resolve,
    save_user_recipe, user_recipes_dir, validate_params, write_thumbnails,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: crtalo recipes <command> [options]\n\
  list [--json] [--dir FOLDER]              built-in and saved recipes\n\
  show <id> [--json] [--dir FOLDER]         one recipe and its parameters\n\
  defaults <id> [--dir FOLDER]              the parameter defaults as JSON\n\
  validate <id> --params FILE [--dir FOLDER]  check parameters, print them normalized\n\
  resolve <id> [--params FILE] [--at X,Y] [--prefix ID] [--dir FOLDER]\n\
                                            print the generated PsychoScript (never runs it)\n\
  thumbs <FOLDER> [--dir FOLDER]            write preview thumbnails as SVG files\n\
  import <FILE.recipe.json> [--dir FOLDER]  validate and save a user recipe\n\
Saved recipes live in the recipes folder of the app data directory unless\n\
--dir says otherwise.";

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn dir_of(args: &[String]) -> PathBuf {
    flag(args, "--dir").map_or_else(user_recipes_dir, PathBuf::from)
}

fn params_of(args: &[String]) -> Result<Value, String> {
    match flag(args, "--params") {
        None => Ok(json!({})),
        Some(path) => {
            let bytes = crate::persistence::read_regular_bounded(Path::new(path), 1024 * 1024)
                .map_err(|e| format!("cannot read {path}: {e}"))?
                .ok_or_else(|| format!("no such file: {path}"))?;
            serde_json::from_slice(&bytes).map_err(|e| format!("{path} is not JSON: {e}"))
        }
    }
}

fn placement_of(args: &[String]) -> Result<Placement, String> {
    let mut placement = Placement::default();
    if let Some(at) = flag(args, "--at") {
        let parts: Vec<&str> = at.split(',').collect();
        let num = |s: &str| {
            s.trim()
                .parse::<f64>()
                .map_err(|_| format!("--at expects X,Y, got {at}"))
        };
        if parts.len() != 2 {
            return Err(format!("--at expects X,Y, got {at}"));
        }
        placement.at = [num(parts[0])?, num(parts[1])?];
    }
    placement.prefix = flag(args, "--prefix").map(str::to_string);
    Ok(placement)
}

fn recipe_for(args: &[String], id: &str) -> Result<RecipeDefinition, String> {
    find_recipe(id, Some(&dir_of(args))).map_err(|e| e.to_string())
}

fn list_text(args: &[String]) -> Result<String, String> {
    let dir = dir_of(args);
    let (all, warnings) = catalog(Some(&dir));
    if has_flag(args, "--json") {
        let summaries: Vec<Value> = all
            .iter()
            .map(|d| serde_json::to_value(d.summary()).unwrap_or(Value::Null))
            .collect();
        return Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({"recipes": summaries, "warnings": warnings}))
                .unwrap_or_default()
        ));
    }
    let mut out = String::new();
    for d in &all {
        let thumb = if super::thumbnail_svg(d).is_some() {
            "thumbnail"
        } else {
            "-"
        };
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{thumb}\n",
            d.id,
            d.title,
            d.category,
            d.source.name()
        ));
    }
    for w in &warnings {
        out.push_str(&format!("! {w}\n"));
    }
    Ok(out)
}

fn show_text(args: &[String], id: &str) -> Result<String, String> {
    let def = recipe_for(args, id)?;
    if has_flag(args, "--json") {
        return Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "summary": def.summary(),
                "params": def.params,
                "defaults": defaults(&def),
                "has_thumbnail": super::thumbnail_svg(&def).is_some(),
            }))
            .unwrap_or_default()
        ));
    }
    let mut out = format!(
        "{} - {}\ncategory: {}\nsource: {}\n{}\nparameters:\n",
        def.id,
        def.title,
        def.category,
        def.source.name(),
        def.description
    );
    for p in &def.params {
        out.push_str(&format!(
            "  {} ({}) default {}",
            p.name,
            p.kind.name(),
            serde_json::to_string(&p.default).unwrap_or_default()
        ));
        if !p.options.is_empty() {
            out.push_str(&format!(" - one of {}", p.options.join(", ")));
        }
        if !p.help.is_empty() {
            out.push_str(&format!("\n    {}", p.help));
        }
        out.push('\n');
    }
    if super::thumbnail_svg(&def).is_some() {
        out.push_str("thumbnail: yes (recipes thumbs exports it)\n");
    }
    Ok(out)
}

/// Runs one recipes command and returns the text it prints. Kept separate
/// from printing so tests can drive every command.
pub(super) fn cli_text(args: &[String]) -> Result<String, String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err(USAGE.into());
    };
    match command {
        "list" => list_text(args),
        "show" => {
            let id = args.get(1).ok_or("show needs a recipe id")?;
            show_text(args, id)
        }
        "defaults" => {
            let id = args.get(1).ok_or("defaults needs a recipe id")?;
            let def = recipe_for(args, id)?;
            Ok(format!(
                "{}\n",
                serde_json::to_string_pretty(&defaults(&def)).unwrap_or_default()
            ))
        }
        "validate" | "validate-params" => {
            let id = args.get(1).ok_or("validate needs a recipe id")?;
            if flag(args, "--params").is_none() {
                return Err("validate needs --params FILE with a JSON object".into());
            }
            let def = recipe_for(args, id)?;
            let normalized =
                validate_params(&def, &params_of(args)?).map_err(|e: RecipeError| e.to_string())?;
            Ok(format!(
                "{}\n",
                serde_json::to_string_pretty(&normalized).unwrap_or_default()
            ))
        }
        "resolve" => {
            let id = args.get(1).ok_or("resolve needs a recipe id")?;
            let def = recipe_for(args, id)?;
            let code =
                resolve(&def, &params_of(args)?, placement_of(args)?).map_err(|e| e.to_string())?;
            Ok(code)
        }
        "thumbs" => {
            let out_dir = args.get(1).ok_or("thumbs needs an output folder")?;
            let (all, _) = catalog(Some(&dir_of(args)));
            let written = write_thumbnails(Path::new(out_dir), &all).map_err(|e| e.to_string())?;
            Ok(format!(
                "wrote {} thumbnail(s) to {out_dir}\n",
                written.len()
            ))
        }
        "import" => {
            let path = args.get(1).ok_or("import needs a recipe file")?;
            let bytes = crate::persistence::read_regular_bounded(
                Path::new(path),
                super::MAX_USER_FILE_BYTES,
            )
            .map_err(|e| format!("cannot read {path}: {e}"))?
            .ok_or_else(|| format!("no such file: {path}"))?;
            let file: super::UserRecipeFile = serde_json::from_slice(&bytes)
                .map_err(|e| format!("{path} is not a recipe file: {e}"))?;
            let def =
                super::file_to_definition(file, Path::new(path)).map_err(|e| e.to_string())?;
            let saved = save_user_recipe(&dir_of(args), &def).map_err(|e| e.to_string())?;
            Ok(format!("saved {saved}\n"))
        }
        _ => Err(USAGE.into()),
    }
}

/// The subcommand entry main.rs registers. Returns None for other commands.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("recipes") {
        return None;
    }
    Some(match cli_text(&args[1..]) {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(e) => Err(e),
    })
}
