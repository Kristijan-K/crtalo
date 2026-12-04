//! Writes a document to a file: `--export OUT` on the command line, and the File menu.
use crate::app::headless::Headless;
use crate::assets::{embedded_folder, folder_for};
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
        if extension_of(&out) == "png" {
            return picture(args, &headless, &out);
        }
        let source = value(args, "--headless-document")
            .or_else(|| value(args, "--file"))
            .ok_or("--export needs --headless-document FILE to say what to draw")?;
        let path = Path::new(source);
        let (document, _) = persistence::load(path)?;
        // Images are read from the drawing's folder, then the shared embedded folder.
        let mut folders = match &headless.assets {
            Some(folder) => vec![folder.clone()],
            None => vec![folder_for(path)],
        };
        folders.push(embedded_folder());
        write(&document, &headless, &out, &folders)
    })())
}

fn headless_error(args: &[String], error: String) -> Option<Result<(), String>> {
    args.iter().any(|a| a == "--export").then_some(Err(error))
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// A PNG, drawn by this same program in snapshot mode so it looks exactly like the screen. The
/// export flags are not passed on; the picture flags are.
fn picture(args: &[String], headless: &Headless, out: &Path) -> Result<(), String> {
    const OWN: [&str; 6] = [
        "--export",
        "--export-scale",
        "--scale",
        "--snap",
        "--frames",
        "--canvas-only",
    ];
    let mut forwarded = Vec::new();
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        if OWN.contains(&arg.as_str()) {
            skip = !arg.eq("--canvas-only");
            continue;
        }
        forwarded.push(arg.clone());
    }
    let scale = headless.export_scale.unwrap_or(1.0);
    let mut command = std::process::Command::new(
        std::env::current_exe().map_err(|e| format!("Cannot find this program: {e}"))?,
    );
    command
        .args(&forwarded)
        .args([
            "--canvas-only",
            "--frames",
            "1",
            "--scale",
            &scale.to_string(),
            "--snap",
        ])
        .arg(out)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY");
    let result = command
        .output()
        .map_err(|e| format!("Cannot start the renderer: {e}"))?;
    if !result.status.success() || !out.is_file() {
        let error = String::from_utf8_lossy(&result.stderr);
        return Err(format!("Rendering the PNG failed: {}", error.trim()));
    }
    Ok(())
}

/// The drawing as SVG text, framed as the flags ask.
fn svg_text(document: &Document, headless: &Headless, assets: &[PathBuf]) -> String {
    let size = headless.size.unwrap_or([1200.0, 800.0]);
    let viewport = headless.viewport(document, size);
    // The same hand the window draws with: the flag's, else the one saved by calibration.
    let mine = headless.hand.or_else(crate::app::hand::saved);
    export::svg(
        document,
        &export::Options {
            viewport: &viewport,
            size,
            dark: headless.dark,
            paper: headless.paper.as_deref(),
            only: headless.only.as_ref(),
            assets,
            mine: mine.as_ref(),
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
        "excalidraw" => {
            let scene = export::excalidraw::scene(
                document,
                headless.paper.as_deref(),
                headless.dark,
                headless.only.as_ref(),
                assets,
            );
            let text = serde_json::to_string_pretty(&scene).map_err(|e| e.to_string())?;
            std::fs::write(out, text).map_err(|e| format!("Cannot write {}: {e}", out.display()))
        }
        other => Err(format!(
            "Cannot export .{other}. Use .svg, .pdf or .excalidraw (PNG comes next)."
        )),
    }
}
