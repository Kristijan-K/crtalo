//! Isolated renderer host (smart import R10, docs/next/smart-import.md §3.1, §4.2, §6).
//!
//! The app asks a separate helper process to rasterise one page of a staged PDF and checks the
//! answer. The helper is killable: a deadline, a cancel flag, output overflow or a crash ends the
//! helper and every process it started (Unix process group). The host validates each answer
//! independently of the helper: frame shape, echoed identifiers, the output path it chose, the
//! PNG signature and header dimensions against the request.
//!
//! Capability is a normal result. `probe` returns `Fault::Unavailable` when the helper or the
//! Poppler tools are missing or lack a needed option; callers show that as a warning, never as a
//! blank picture. Nothing here links a library or edits Cargo.toml.
//!
//! Wiring: the helper is `helper::helper_main`, reached through the crtalo binary's hidden
//! `--render-helper` argument; `binary_helper_command` builds that `HelperCommand`. The sandbox
//! canary uses the hidden `--render-sandbox-canary` argument. Every Poppler child runs under the
//! Linux sandbox (`sandbox/`); if confinement or its canary is unavailable, the helper returns
//! `Fault::Unavailable` instead of starting a backend process.
//!
//! Measured capability and gaps: docs/next/smart-import-backends.md.

mod child;
/// The helper side: `helper::helper_main()` is reached through the binary's hidden helper arg.
pub(crate) mod helper;
mod poppler;
mod protocol;
pub(crate) mod sandbox;

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub(crate) use protocol::{Clip, Target};

/// Largest long edge a caller may ask for, in pixels.
pub(crate) const MAX_LONG_EDGE_PX: u32 = 4096;
/// Pixel budget of one rendered PNG.
pub(crate) const MAX_PIXELS: u64 = 4096 * 4096;
/// Byte budget of one rendered PNG.
pub(crate) const MAX_PNG_BYTES: u64 = 32 * 1024 * 1024;
/// Largest staged input the helper will open.
pub(crate) const MAX_INPUT_BYTES: u64 = 256 * 1024 * 1024;
/// Helper-side ceiling for one render.
pub(crate) const MAX_DEADLINE: Duration = Duration::from_secs(60);
/// Total budget for a capability probe.
pub(crate) const PROBE_DEADLINE: Duration = Duration::from_secs(30);

/// How long the host waits past a helper deadline, so the helper can answer `timeout` itself.
const HOST_SLACK: Duration = Duration::from_secs(2);
/// SIGTERM to SIGKILL grace for a stopped helper group.
const KILL_GRACE: Duration = Duration::from_secs(2);
const STDERR_TAIL: usize = 4096;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Why a render or probe did not produce a picture. Every variant is a reportable outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fault {
    /// Normal capability result: the helper or its backend is absent or unusable.
    Unavailable { reason: String },
    /// The helper or backend passed its deadline and was killed.
    Timeout,
    /// The caller set the cancel flag; the helper was stopped.
    Cancelled,
    /// The helper exited abnormally (signal or non-zero status) before answering.
    Crashed { detail: String },
    /// The answer was not one valid frame, or did not match the request or the PNG.
    Malformed { detail: String },
    /// The answer or the output exceeded a byte or pixel budget; it was discarded.
    TooLarge { detail: String },
    /// The helper refused the request with a stable code (for example `page_out_of_range`).
    Rejected { code: String, message: String },
    /// Spawning or private-directory I/O failed in the host.
    Io { detail: String },
}

/// The program that answers render requests. `args` and `envs` are passed as given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HelperCommand {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(OsString, OsString)>,
}

/// The crtalo binary itself, re-entered through the hidden render helper argument.
pub(crate) fn binary_helper_command() -> std::io::Result<HelperCommand> {
    Ok(HelperCommand {
        program: crate::process::this_program()?,
        args: vec![OsString::from(helper::HELPER_ARG)],
        envs: Vec::new(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Renderer {
    /// For example `poppler pdftocairo 26.11.0`.
    pub name: String,
    /// Options the backend was verified to accept, for example `transparent`, `crop`.
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RenderRequest<'a> {
    /// Opaque unit key, echoed back and checked.
    pub unit: &'a str,
    /// The host's private, validated copy of the PDF.
    pub input: &'a Path,
    /// 1-based page.
    pub page: u32,
    pub target: Target,
    /// Pixels along the longer side of the displayed page.
    pub long_edge_px: u32,
    /// Pixel crop of the full-page raster; `None` for the whole page.
    pub clip: Option<Clip>,
    /// Transparent background instead of white (PNG alpha).
    pub transparent: bool,
    pub deadline: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rendered {
    pub unit: String,
    pub page: u32,
    pub width_px: u32,
    pub height_px: u32,
    /// Maps displayed page points (top-left origin, y down, after /Rotate) to pixels of this PNG:
    /// `x' = a*x + c*y + tx`, `y' = b*x + d*y + ty` in the `Affine` order `[a, b, c, d, tx, ty]`.
    /// Here `[s, 0, 0, s, -clip.x, -clip.y]` with `s = long_edge / longest side (pt)`.
    pub transform: [f64; 6],
    pub renderer: String,
    pub png: Vec<u8>,
}

pub(crate) struct RenderHost {
    helper: HelperCommand,
    /// Parent of the per-request private directories (mode 0700 on Unix).
    work_root: PathBuf,
}

impl RenderHost {
    pub(crate) fn new(helper: HelperCommand, work_root: PathBuf) -> Self {
        Self { helper, work_root }
    }

    /// Asks the helper what it can do. Missing helper or backend is `Fault::Unavailable`.
    pub(crate) fn probe(&self, cancel: Option<&AtomicBool>) -> Result<Renderer, Fault> {
        platform_gate()?;
        let request = protocol::Request::Probe {
            v: protocol::VERSION,
        };
        let response = self.call(&request, PROBE_DEADLINE, cancel)?;
        if !response.ok {
            return Err(fault_from_error(response.error));
        }
        let name = response
            .renderer
            .ok_or_else(|| malformed("probe answer has no renderer name"))?;
        let features = response
            .features
            .ok_or_else(|| malformed("probe answer has no feature list"))?;
        Ok(Renderer { name, features })
    }

    /// Renders one page and checks the answer and the PNG against the request.
    pub(crate) fn render(
        &self,
        request: &RenderRequest<'_>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Rendered, Fault> {
        platform_gate()?;
        let input = validated_input(request.input)?;
        let input_text = input
            .to_str()
            .ok_or_else(|| rejected("bad_input", "input path is not UTF-8"))?
            .to_owned();
        if request.deadline.is_zero() {
            return Err(rejected("bad_input", "deadline must be positive"));
        }
        let deadline = request.deadline.min(MAX_DEADLINE);
        let private = PrivateDir::create(&self.work_root)?;
        let out = private.path().join("page.png");
        let out_text = out.to_string_lossy().into_owned();

        let wire = protocol::Request::Render {
            v: protocol::VERSION,
            unit: request.unit.to_owned(),
            page: request.page,
            target: request.target,
            long_edge_px: request.long_edge_px,
            clip: request.clip,
            transparent: request.transparent,
            deadline_ms: u64::try_from(deadline.as_millis()).unwrap_or(u64::MAX),
            input: input_text,
            out: out_text.clone(),
        };
        let response = self.call(&wire, deadline, cancel)?;
        if !response.ok {
            return Err(fault_from_error(response.error));
        }
        if response.unit.as_deref() != Some(request.unit)
            || response.page != Some(request.page)
            || response.out.as_deref() != Some(out_text.as_str())
        {
            return Err(malformed(
                "answer does not echo the request's unit, page and output",
            ));
        }
        let renderer = response
            .renderer
            .clone()
            .ok_or_else(|| malformed("answer has no renderer name"))?;
        let page_pt = response
            .page_pt
            .filter(|[w, h]| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
            .ok_or_else(|| malformed("answer has no usable page size"))?;
        let scale = response
            .scale
            .filter(|s| s.is_finite() && *s > 0.0)
            .ok_or_else(|| malformed("answer has no usable scale"))?;
        let (width, height) = match (response.width, response.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
            _ => return Err(malformed("answer has no usable pixel size")),
        };

        let png = read_output(&out)?;
        let (png_w, png_h) = png_dimensions(&png)?;
        if (png_w, png_h) != (width, height) {
            return Err(malformed("PNG header disagrees with the answer's size"));
        }
        match request.clip {
            Some(clip) if (clip.w, clip.h) != (width, height) => {
                return Err(malformed("PNG is not the requested clip size"));
            }
            Some(_) => {}
            None => {
                let expected = [(page_pt[0] * scale).ceil(), (page_pt[1] * scale).ceil()];
                let close = |got: u32, want: f64| (f64::from(got) - want).abs() <= 1.0;
                if !close(width, expected[0]) || !close(height, expected[1]) {
                    return Err(malformed("PNG size does not match page size times scale"));
                }
            }
        }
        let (cx, cy) = request
            .clip
            .map_or((0.0, 0.0), |c| (f64::from(c.x), f64::from(c.y)));
        Ok(Rendered {
            unit: request.unit.to_owned(),
            page: request.page,
            width_px: width,
            height_px: height,
            transform: [scale, 0.0, 0.0, scale, -cx, -cy],
            renderer,
            png,
        })
    }

    /// One request, one answer, under a deadline. The helper is killed when the deadline passes.
    fn call(
        &self,
        request: &protocol::Request,
        deadline: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<protocol::Response, Fault> {
        let stdin = protocol::encode_request(request).map_err(|e| Fault::Io {
            detail: format!("cannot encode request: {e}"),
        })?;
        let spec = child::Spec {
            program: self.helper.program.clone(),
            args: self.helper.args.clone(),
            envs: self.helper.envs.clone(),
            env_clear: false,
            confinement: None,
            stdin,
            deadline: deadline + HOST_SLACK,
            grace: KILL_GRACE,
            max_stdout: protocol::MAX_STDOUT_BYTES,
            max_stderr: STDERR_TAIL,
        };
        let output = child::run(spec, cancel).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Fault::Unavailable {
                    reason: format!(
                        "render helper {} is not installed",
                        self.helper.program.display()
                    ),
                }
            } else {
                Fault::Io {
                    detail: format!("cannot start render helper: {e}"),
                }
            }
        })?;
        match output.end {
            child::End::Deadline => Err(Fault::Timeout),
            child::End::Cancelled => Err(Fault::Cancelled),
            child::End::OutputTooLarge => Err(Fault::TooLarge {
                detail: "helper output exceeds its stdout budget".to_owned(),
            }),
            child::End::Exited(exit) if !exit.success() => {
                let tail = String::from_utf8_lossy(&output.stderr);
                Err(Fault::Crashed {
                    detail: format!("helper exited ({exit:?}): {}", tail.trim()),
                })
            }
            child::End::Exited(_) => {
                protocol::decode_frame(&output.stdout).map_err(|e| malformed(e.detail()))
            }
        }
    }
}

fn fault_from_error(error: Option<protocol::ErrorBody>) -> Fault {
    let Some(error) = error else {
        return malformed("refusal carries no error body");
    };
    match error.code.as_str() {
        poppler::code::BACKEND_MISSING | poppler::code::BACKEND_UNUSABLE => Fault::Unavailable {
            reason: error.message,
        },
        poppler::code::TIMEOUT => Fault::Timeout,
        poppler::code::BACKEND_FAILED => Fault::Crashed {
            detail: error.message,
        },
        poppler::code::OUTPUT_TOO_LARGE => Fault::TooLarge {
            detail: error.message,
        },
        _ => Fault::Rejected {
            code: error.code,
            message: error.message,
        },
    }
}

fn malformed(detail: &str) -> Fault {
    Fault::Malformed {
        detail: detail.to_owned(),
    }
}

fn rejected(code: &str, message: &str) -> Fault {
    Fault::Rejected {
        code: code.to_owned(),
        message: message.to_owned(),
    }
}

#[cfg(unix)]
fn platform_gate() -> Result<(), Fault> {
    Ok(())
}

/// Windows and macOS have no process-group kill here yet, so the isolation guarantee does not
/// hold; the host refuses to run instead of rendering unisolated.
#[cfg(not(unix))]
fn platform_gate() -> Result<(), Fault> {
    Err(Fault::Unavailable {
        reason: "isolated rendering is not implemented on this platform yet".to_owned(),
    })
}

fn validated_input(path: &Path) -> Result<PathBuf, Fault> {
    if !path.is_absolute() {
        return Err(rejected("bad_input", "input must be an absolute path"));
    }
    let meta = std::fs::metadata(path).map_err(|e| Fault::Io {
        detail: format!("input is unreadable: {e}"),
    })?;
    if !meta.is_file() || meta.len() > MAX_INPUT_BYTES {
        return Err(rejected(
            "bad_input",
            "input must be a regular file within the size budget",
        ));
    }
    Ok(path.to_path_buf())
}

fn read_output(path: &Path) -> Result<Vec<u8>, Fault> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| malformed(&format!("helper wrote no output: {e}")))?;
    if !meta.is_file() {
        return Err(malformed("output is not a regular file"));
    }
    if meta.len() > MAX_PNG_BYTES {
        return Err(Fault::TooLarge {
            detail: "rendered PNG exceeds the byte budget".to_owned(),
        });
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_PNG_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| Fault::Io {
            detail: format!("cannot read output: {e}"),
        })?;
    Ok(bytes)
}

/// Width and height from the IHDR chunk, after checking the signature and the pixel budget.
pub(crate) fn png_dimensions(bytes: &[u8]) -> Result<(u32, u32), Fault> {
    if bytes.len() < 24 || bytes[..8] != PNG_SIGNATURE || &bytes[12..16] != b"IHDR" {
        return Err(malformed("output is not a PNG"));
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Fault::TooLarge {
            detail: "PNG dimensions are outside the pixel budget".to_owned(),
        });
    }
    Ok((width, height))
}

/// A directory only this request uses, removed when dropped.
struct PrivateDir {
    path: PathBuf,
}

impl PrivateDir {
    fn create(root: &Path) -> Result<Self, Fault> {
        let path = root.join(format!("crtalo-render-{}", uuid::Uuid::new_v4().simple()));
        create_private_dir(&path).map_err(|e| Fault::Io {
            detail: format!("cannot create private render directory: {e}"),
        })?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

/// Creates a directory readable only by this user where the platform supports modes.
#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
