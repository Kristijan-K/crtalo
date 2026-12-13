//! Mermaid diagrams drawn as pictures: a hidden headless mode of this program draws one diagram
//! to PNG, and the paste chooser runs it as a child process, so drawing never touches the window.
use crate::render::Theme;
use rune::{AppSpec, Cx, El, col, text};
use rune_kit::markdown::MarkdownStyle;
use std::path::Path;
use std::process::Command;

/// The flag that switches the program to draw one Mermaid file.
const FLAG: &str = "--render-mermaid";
/// The picture's window, in points. Taller and wider than most diagrams; the picture is cut to
/// what was drawn.
const SIZE: &str = "1200x900";
/// Pixels of paper kept around the drawing.
const MARGIN: u32 = 24;

fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|a| a[0] == flag)
        .map(|a| a[1].as_str())
}

/// Whether this run is the hidden picture mode.
pub fn requested(args: &[String]) -> bool {
    args.iter().any(|a| a == FLAG)
}

/// The picture state: the Mermaid text read from the file, and the theme.
pub struct Picture {
    source: String,
    dark: bool,
}

fn init() -> Picture {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let source = value(&args, FLAG)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    Picture {
        source,
        dark: value(&args, "--theme") == Some("dark"),
    }
}

fn view(s: &Picture, _cx: &mut Cx<Picture>) -> El {
    let paper = Theme::on_paper(None, s.dark).paper;
    let body = match rune_kit::mermaid::render(&s.source, &MarkdownStyle::neutral(s.dark)) {
        Some(diagram) => diagram,
        None => text("This diagram cannot be drawn"),
    };
    col().fill(paper).padding(24.0).child(body)
}

/// Runs the picture mode: the diagram in the file, in a window that `--snap` renders.
pub fn run_picture() {
    let spec = AppSpec::new("Crtalo", (1200.0, 900.0), init, view);
    rune::App::new(spec).run();
}

/// The diagram `source` as PNG bytes, cut to the drawing. Runs this program in picture mode.
pub fn render_png(source: &str, dark: bool) -> Result<Vec<u8>, String> {
    let dir = std::env::temp_dir().join(format!("crtalo-mermaid-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot make a folder to draw in: {e}"))?;
    let result = draw(&dir, source, dark);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn draw(dir: &Path, source: &str, dark: bool) -> Result<Vec<u8>, String> {
    let input = dir.join("diagram.mmd");
    let output = dir.join("diagram.png");
    std::fs::write(&input, source).map_err(|e| format!("Cannot write the diagram: {e}"))?;
    let program =
        crate::process::this_program().map_err(|e| format!("Cannot find this program: {e}"))?;
    let mut render = Command::new(program);
    render
        .arg(FLAG)
        .arg(&input)
        .args(["--snap"])
        .arg(&output)
        .args(["--size", SIZE, "--scale", "2", "--frames", "1"])
        .args(["--theme", if dark { "dark" } else { "light" }])
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY");
    crate::process::hide_console(&mut render);
    let result = render
        .output()
        .map_err(|e| format!("Cannot start the renderer: {e}"))?;
    if !result.status.success() || !output.is_file() {
        let error = String::from_utf8_lossy(&result.stderr);
        return Err(format!("Drawing the diagram failed: {}", error.trim()));
    }
    let png = std::fs::read(&output).map_err(|e| format!("Cannot read the picture: {e}"))?;
    trim_to_drawing(&png)
}

/// The picture cut to the pixels that differ from the paper in its corner, with a margin.
pub fn trim_to_drawing(png: &[u8]) -> Result<Vec<u8>, String> {
    let picture = image::load_from_memory(png)
        .map_err(|e| format!("Cannot read the picture: {e}"))?
        .to_rgba8();
    let (w, h) = picture.dimensions();
    if w == 0 || h == 0 {
        return Err("The diagram drew nothing".into());
    }
    let paper = *picture.get_pixel(0, 0);
    let differs = |p: &image::Rgba<u8>| p.0.iter().zip(paper.0).any(|(a, b)| a.abs_diff(b) > 6);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in picture.enumerate_pixels() {
        if differs(p) {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return Err("The diagram drew nothing".into());
    }
    let left = x0.saturating_sub(MARGIN);
    let top = y0.saturating_sub(MARGIN);
    let right = (x1 + MARGIN).min(w);
    let bottom = (y1 + MARGIN).min(h);
    let cropped =
        image::imageops::crop_imm(&picture, left, top, right - left, bottom - top).to_image();
    let mut out = std::io::Cursor::new(Vec::new());
    cropped
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("Cannot write the picture: {e}"))?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut img = image::RgbaImage::new(w, h);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba(paint(x, y));
        }
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn the_picture_is_cut_to_the_drawing_with_a_margin() {
        let paper = [249, 248, 253, 255];
        let bytes = png(200, 150, |x, y| {
            if (40..60).contains(&x) && (30..50).contains(&y) {
                [0, 0, 0, 255]
            } else {
                paper
            }
        });
        let trimmed = image::load_from_memory(&trim_to_drawing(&bytes).unwrap()).unwrap();
        // A 20 by 20 drawing with 24 points of paper around it.
        assert_eq!((trimmed.width(), trimmed.height()), (68, 68));
    }

    #[test]
    fn a_blank_picture_is_an_error_not_an_empty_file() {
        let bytes = png(40, 40, |_, _| [249, 248, 253, 255]);
        assert!(trim_to_drawing(&bytes).is_err());
    }
}
