//! The one backend this module can drive today: Poppler's `pdfinfo` and `pdftocairo` CLI tools,
//! run as child processes of the helper. Runs only inside the helper, never in the app process.
//!
//! Measured on Poppler 26.11 (see docs/next/smart-import-backends.md, bench/import-probe/):
//! - `-r <dpi>` gives an exact scale of `dpi / 72`; output size is `ceil(points * scale)`.
//! - `/Rotate` is applied by the rasteriser; `pdfinfo` reports the unrotated box and `rot`.
//! - `-transp` writes RGBA with a transparent page background.
//! - `-x -y -W -H` crop in output pixels; a crop past the bitmap fails and leaves no valid PNG.
//! - Nothing here can isolate a subtree of the page: the whole page is painted.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::child::{self, End, Spec};
use super::protocol::{Clip, Target};
use super::sandbox;
use super::{MAX_LONG_EDGE_PX, MAX_PIXELS, MAX_PNG_BYTES};

pub(crate) const PDFTOCAIRO: &str = "pdftocairo";
pub(crate) const PDFINFO: &str = "pdfinfo";

/// Stable codes the helper returns; the host maps them to `Fault`.
pub(crate) mod code {
    pub const BACKEND_MISSING: &str = "backend_missing";
    pub const BACKEND_UNUSABLE: &str = "backend_unusable";
    pub const BACKEND_FAILED: &str = "backend_failed";
    pub const TIMEOUT: &str = "timeout";
    pub const BAD_INPUT: &str = "bad_input";
    pub const PAGE_OUT_OF_RANGE: &str = "page_out_of_range";
    pub const CLIP_OUT_OF_BOUNDS: &str = "clip_out_of_bounds";
    pub const UNSUPPORTED_TARGET: &str = "unsupported_target";
    pub const RENDER_FAILED: &str = "render_failed";
    pub const OUTPUT_TOO_LARGE: &str = "output_too_large";
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BackendError {
    pub code: &'static str,
    pub message: String,
}

impl BackendError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Poppler features the pipeline needs. A missing one makes the backend unusable, not partly used.
const REQUIRED_FEATURES: [(&str, &str); 6] = [
    ("png", "-png"),
    ("singlefile", "-singlefile"),
    ("transparent", "-transp"),
    ("resolution", "-r <fp>"),
    ("crop", "-W <int>"),
    ("cropbox", "-cropbox"),
];

pub(crate) struct Probed {
    pub renderer: String,
    pub features: Vec<String>,
}

/// `poppler pdftocairo <version>`, from one `pdftocairo -v` call.
pub(crate) fn version(deadline: Duration, scratch: &Path) -> Result<String, BackendError> {
    let version_text = tool_text(PDFTOCAIRO, &["-v"], deadline, scratch)?;
    let version = version_text
        .split_whitespace()
        .skip_while(|word| *word != "version")
        .nth(1)
        .ok_or_else(|| {
            BackendError::new(code::BACKEND_UNUSABLE, "pdftocairo -v printed no version")
        })?;
    Ok(format!("poppler pdftocairo {version}"))
}

pub(crate) fn probe(deadline: Duration, scratch: &Path) -> Result<Probed, BackendError> {
    require_tool(PDFINFO, deadline, scratch)?;
    let renderer = version(deadline, scratch)?;
    let help = tool_text(PDFTOCAIRO, &["-h"], deadline, scratch)?;
    let mut features = Vec::new();
    let mut missing = Vec::new();
    for (name, needle) in REQUIRED_FEATURES {
        if help.contains(needle) {
            features.push(name.to_owned());
        } else {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        return Err(BackendError::new(
            code::BACKEND_UNUSABLE,
            format!("pdftocairo lacks required options: {}", missing.join(", ")),
        ));
    }
    Ok(Probed { renderer, features })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PageInfo {
    pub pages: u32,
    /// Displayed size after /Rotate, points, top-left origin.
    pub width_pt: f64,
    pub height_pt: f64,
}

/// Page count and the displayed size of one page. Two calls: `pdfinfo` exits non-zero for a page
/// past the end, which must be reported as `page_out_of_range`, not as a broken file.
pub(crate) fn page_info(
    input: &Path,
    page: u32,
    deadline: Duration,
    scratch: &Path,
) -> Result<PageInfo, BackendError> {
    let page_arg = page.to_string();
    let count_text = tool_text_args(
        PDFINFO,
        &[input.as_os_str().to_owned()],
        deadline,
        Some(input),
        scratch,
    )
    .map_err(unreadable)?;
    let pages = page_count(&count_text)
        .ok_or_else(|| BackendError::new(code::BAD_INPUT, "pdfinfo reported no page count"))?;
    if page == 0 || page > pages {
        return Err(BackendError::new(
            code::PAGE_OUT_OF_RANGE,
            format!("page {page} is outside 1..={pages}"),
        ));
    }
    let args = [
        OsString::from("-f"),
        OsString::from(&page_arg),
        OsString::from("-l"),
        OsString::from(&page_arg),
        input.as_os_str().to_owned(),
    ];
    let text =
        tool_text_args(PDFINFO, &args, deadline, Some(input), scratch).map_err(unreadable)?;
    parse_pdfinfo(&text, page)
}

fn unreadable(mut error: BackendError) -> BackendError {
    if error.code == code::BACKEND_FAILED {
        error.code = code::BAD_INPUT;
    }
    error
}

/// The `Pages:` line of a plain `pdfinfo` run.
pub(crate) fn page_count(text: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        (words.first() == Some(&"Pages:")).then(|| words.get(1)?.parse::<u32>().ok())?
    })
}

/// Parses the lines `Page    N size:  W x H pts` and `Page    N rot:   R` of a `pdfinfo -f N -l N`
/// run. The page must be present and in range.
pub(crate) fn parse_pdfinfo(text: &str, page: u32) -> Result<PageInfo, BackendError> {
    let pages = page_count(text)
        .ok_or_else(|| BackendError::new(code::BAD_INPUT, "pdfinfo reported no page count"))?;
    let mut size = None;
    let mut rotation = 0i64;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first() == Some(&"Page")
            && words.get(1).and_then(|w| w.parse::<u32>().ok()) == Some(page)
        {
            match words.get(2) {
                Some(&"size:") => {
                    let w = words.get(3).and_then(|w| w.parse::<f64>().ok());
                    let h = words.get(5).and_then(|w| w.parse::<f64>().ok());
                    size = w.zip(h);
                }
                Some(&"rot:") => {
                    rotation = words
                        .get(3)
                        .and_then(|w| w.parse::<i64>().ok())
                        .unwrap_or(0);
                }
                _ => {}
            }
        }
    }
    if page == 0 || page > pages {
        return Err(BackendError::new(
            code::PAGE_OUT_OF_RANGE,
            format!("page {page} is outside 1..={pages}"),
        ));
    }
    let (w, h) = size.ok_or_else(|| {
        BackendError::new(
            code::BAD_INPUT,
            format!("pdfinfo gave no size for page {page}"),
        )
    })?;
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(BackendError::new(
            code::BAD_INPUT,
            "page has an empty or non-finite box",
        ));
    }
    let quarter_turn = rotation.rem_euclid(360) % 180 == 90;
    let (width_pt, height_pt) = if quarter_turn { (h, w) } else { (w, h) };
    Ok(PageInfo {
        pages,
        width_pt,
        height_pt,
    })
}

pub(crate) struct Render<'a> {
    pub input: &'a Path,
    pub page: u32,
    pub target: Target,
    pub long_edge_px: u32,
    pub clip: Option<Clip>,
    pub transparent: bool,
    pub out: &'a Path,
    pub deadline: Duration,
}

/// What the backend produced, before the host re-checks the PNG.
pub(crate) struct Rasterised {
    pub renderer: String,
    pub page_pt: [f64; 2],
    pub scale: f64,
}

pub(crate) fn render(job: &Render<'_>, scratch: &Path) -> Result<Rasterised, BackendError> {
    if job.target == Target::Isolated {
        return Err(BackendError::new(
            code::UNSUPPORTED_TARGET,
            "isolated object rendering needs a display-list backend; Poppler paints the whole page",
        ));
    }
    if job.long_edge_px == 0 || job.long_edge_px > MAX_LONG_EDGE_PX {
        return Err(BackendError::new(code::BAD_INPUT, "long edge out of range"));
    }
    let info = page_info(job.input, job.page, job.deadline, scratch)?;
    let longest = info.width_pt.max(info.height_pt);
    let scale = f64::from(job.long_edge_px) / longest;
    let full_w = (info.width_pt * scale).ceil() as u64;
    let full_h = (info.height_pt * scale).ceil() as u64;
    if let Some(clip) = job.clip {
        let fits = clip.w > 0
            && clip.h > 0
            && u64::from(clip.x) + u64::from(clip.w) <= full_w
            && u64::from(clip.y) + u64::from(clip.h) <= full_h;
        if !fits {
            return Err(BackendError::new(
                code::CLIP_OUT_OF_BOUNDS,
                format!("clip is outside the {full_w}x{full_h} raster"),
            ));
        }
    }
    let prefix = scratch.join(format!("render-{}", uuid::Uuid::new_v4().simple()));
    let temp_png = prefix.with_extension("png");
    let mut args: Vec<OsString> = vec![
        "-png".into(),
        "-singlefile".into(),
        "-cropbox".into(),
        "-f".into(),
        job.page.to_string().into(),
        "-l".into(),
        job.page.to_string().into(),
        "-r".into(),
        format!("{:.9}", scale * 72.0).into(),
    ];
    if job.transparent {
        args.push("-transp".into());
    }
    if let Some(clip) = job.clip {
        for (flag, value) in [
            ("-x", clip.x),
            ("-y", clip.y),
            ("-W", clip.w),
            ("-H", clip.h),
        ] {
            args.push(flag.into());
            args.push(value.to_string().into());
        }
    }
    args.push(job.input.as_os_str().to_owned());
    args.push(prefix.as_os_str().to_owned());

    let outcome = run_tool(
        PDFTOCAIRO,
        args,
        job.deadline,
        4096,
        Some(job.input),
        scratch,
    );
    let result = match outcome {
        Ok(_) => check_png(&temp_png),
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        let _ = std::fs::remove_file(&temp_png);
        return Err(e);
    }
    let renderer = match version(job.deadline, scratch) {
        Ok(renderer) => renderer,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_png);
            return Err(e);
        }
    };
    if let Err(e) = copy_new_file(&temp_png, job.out) {
        let _ = std::fs::remove_file(&temp_png);
        return Err(e);
    }
    let _ = std::fs::remove_file(&temp_png);
    Ok(Rasterised {
        renderer,
        page_pt: [info.width_pt, info.height_pt],
        scale,
    })
}

/// Copies the confined tool's scratch output into the host-owned output path without replacing
/// an existing file.
fn copy_new_file(source: &Path, destination: &Path) -> Result<(), BackendError> {
    let copied = (|| -> std::io::Result<()> {
        let mut input = std::fs::File::open(source)?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        std::io::copy(&mut input, &mut output)?;
        Ok(())
    })();
    if let Err(e) = copied {
        let _ = std::fs::remove_file(destination);
        return Err(BackendError::new(
            code::RENDER_FAILED,
            format!("cannot write rendered output: {e}"),
        ));
    }
    Ok(())
}

/// Confirms the file is one PNG within the byte and pixel budgets; returns its size.
pub(crate) fn check_png(path: &Path) -> Result<(u32, u32), BackendError> {
    let meta = std::fs::metadata(path)
        .map_err(|e| BackendError::new(code::RENDER_FAILED, format!("no output written: {e}")))?;
    if !meta.is_file() {
        return Err(BackendError::new(
            code::RENDER_FAILED,
            "output is not a regular file",
        ));
    }
    if meta.len() > MAX_PNG_BYTES {
        return Err(BackendError::new(
            code::OUTPUT_TOO_LARGE,
            "rendered PNG exceeds the byte budget",
        ));
    }
    let reader = image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| BackendError::new(code::RENDER_FAILED, format!("cannot read output: {e}")))?;
    if reader.format() != Some(image::ImageFormat::Png) {
        return Err(BackendError::new(
            code::RENDER_FAILED,
            "output is not a PNG",
        ));
    }
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| BackendError::new(code::RENDER_FAILED, format!("PNG header invalid: {e}")))?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(BackendError::new(
            code::OUTPUT_TOO_LARGE,
            "rendered PNG exceeds the pixel budget",
        ));
    }
    Ok((w, h))
}

fn require_tool(program: &str, deadline: Duration, scratch: &Path) -> Result<(), BackendError> {
    tool_text(program, &["-v"], deadline, scratch).map(|_| ())
}

fn tool_text(
    program: &str,
    args: &[&str],
    deadline: Duration,
    scratch: &Path,
) -> Result<String, BackendError> {
    let owned: Vec<OsString> = args.iter().map(OsString::from).collect();
    tool_text_args(program, &owned, deadline, None, scratch)
}

fn tool_text_args(
    program: &str,
    args: &[OsString],
    deadline: Duration,
    input: Option<&Path>,
    scratch: &Path,
) -> Result<String, BackendError> {
    let out = run_tool(program, args.to_vec(), deadline, 64 * 1024, input, scratch)?;
    // pdftocairo and pdfinfo print some help and version text on stderr; read both streams.
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    true
}

/// Resolves a tool through the helper's PATH to an absolute path, which is then the only
/// executable the sandbox grants.
fn resolve_tool(program: &str) -> Result<PathBuf, BackendError> {
    let missing =
        || BackendError::new(code::BACKEND_MISSING, format!("{program} is not installed"));
    let path = Path::new(program);
    if path.is_absolute() {
        return is_executable_file(path)
            .then(|| path.to_path_buf())
            .ok_or_else(missing);
    }
    let search = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
    for dir in std::env::split_paths(&search) {
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(program);
        if is_executable_file(&candidate) {
            return Ok(candidate);
        }
    }
    Err(missing())
}

/// Runs a backend tool with a deadline inside the sandbox. Non-zero exit is `BACKEND_FAILED`
/// with the stderr head.
fn run_tool(
    program: &str,
    args: Vec<OsString>,
    deadline: Duration,
    max_stdout: usize,
    input: Option<&Path>,
    scratch: &Path,
) -> Result<child::Output, BackendError> {
    let resolved = resolve_tool(program)?;
    let policy = sandbox::tool_policy(&resolved, scratch, input);
    let confinement = sandbox::prepare(&policy).map_err(|reason| {
        BackendError::new(
            code::BACKEND_UNUSABLE,
            format!("Poppler sandbox is not available: {reason}"),
        )
    })?;
    let spec = Spec {
        program: resolved,
        args,
        envs: sandbox::confined_env(scratch),
        env_clear: true,
        confinement: Some(confinement),
        stdin: Vec::new(),
        deadline,
        grace: Duration::from_secs(2),
        max_stdout,
        max_stderr: 4096,
    };
    let out = match child::run(spec, None) {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(BackendError::new(
                code::BACKEND_MISSING,
                format!("{program} is not installed"),
            ));
        }
        Err(e) => {
            return Err(BackendError::new(
                code::BACKEND_FAILED,
                format!("{program} did not start: {e}"),
            ));
        }
    };
    match out.end {
        End::Deadline => Err(BackendError::new(
            code::TIMEOUT,
            format!("{program} passed its deadline"),
        )),
        End::OutputTooLarge => Err(BackendError::new(
            code::BACKEND_FAILED,
            format!("{program} printed too much"),
        )),
        End::Cancelled => Err(BackendError::new(
            code::BACKEND_FAILED,
            format!("{program} was cancelled"),
        )),
        End::Exited(exit) if exit.success() => Ok(out),
        End::Exited(exit) => {
            let tail = String::from_utf8_lossy(&out.stderr);
            Err(BackendError::new(
                code::BACKEND_FAILED,
                format!("{program} exited with {exit:?}: {}", tail.trim()),
            ))
        }
    }
}
