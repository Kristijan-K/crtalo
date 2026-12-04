//! Writes a document to a file: `--export OUT` on the command line, and the File menu.
use crate::app::headless::Headless;
use crate::assets::folder_for;
use crate::export::{self, pdf};
use crate::persistence;
use crate::scene::Document;
use std::path::{Path, PathBuf};

/// The flag value of `flag` in `args`, if present.
fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|a| a[0] == flag)
        .map(|a| a[1].as_str())
}

/// Runs `--export OUT` if it was given. `None` means this is not an export run and the app
/// should start as usual; `Some` is the result of the export, with no window opened.
pub fn run(args: &[String]) -> Option<Result<(), String>> {
    let headless = match Headless::parse(args) {
        Ok(headless) => headless,
        Err(e) => return headless_error(args, e),
    };
    let out = headless.export.clone()?;
    Some((|| {
        let source = value(args, "--headless-document")
            .or_else(|| value(args, "--file"))
            .ok_or("--export needs --headless-document FILE to say what to draw")?;
        let path = Path::new(source);
        let (document, _) = persistence::load(path)?;
        let folders = match &headless.assets {
            Some(folder) => vec![folder.clone()],
            None => vec![folder_for(path)],
        };
        write(&document, &headless, &out, &folders)
    })())
}

fn headless_error(args: &[String], error: String) -> Option<Result<(), String>> {
    args.iter().any(|a| a == "--export").then_some(Err(error))
}

/// The drawing as SVG text, framed as the flags ask.
fn svg_text(document: &Document, headless: &Headless, assets: &[PathBuf]) -> String {
    let size = headless.size.unwrap_or([1200.0, 800.0]);
    let viewport = headless.viewport(document, size);
    export::svg(
        document,
        &export::Options {
            viewport: &viewport,
            size,
            dark: headless.dark,
            paper: headless.paper.as_deref(),
            only: headless.only.as_ref(),
            assets,
        },
    )
}

/// Writes `document` to `out`, the format given by its extension.
pub fn write(
    document: &Document,
    headless: &Headless,
    out: &Path,
    assets: &[PathBuf],
) -> Result<(), String> {
    let extension = out
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match extension.as_str() {
        "svg" => {
            let text = svg_text(document, headless, assets);
            std::fs::write(out, text).map_err(|e| format!("Cannot write {}: {e}", out.display()))
        }
        "pdf" => {
            let text = svg_text(document, headless, assets);
            let bytes = pdf::from_svg(&text)?;
            std::fs::write(out, bytes).map_err(|e| format!("Cannot write {}: {e}", out.display()))
        }
        other => Err(format!(
            "Cannot export .{other} yet. Use .svg (PNG, PDF and Excalidraw come next)."
        )),
    }
}
