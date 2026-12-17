//! Helper side of the render RPC. The app runs this in a separate process through the crtalo
//! binary's hidden `--render-helper` argument; nothing here runs in the app process.
//!
//! The helper validates every request itself, because it is the process that touches files and
//! backends. It never trusts the host's checks to stand in for its own. Before any backend work it
//! checks that the Linux sandbox is available and passes its canary; every Poppler child runs
//! confined, and failure is reported as an unavailable capability rather than running unconfined.

use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::poppler::{self, BackendError, Render, code};
use super::protocol::{self, Request, Response};
use super::sandbox::{self, canary};
use super::{MAX_DEADLINE, MAX_INPUT_BYTES, MAX_LONG_EDGE_PX};

/// Hidden argument that re-enters the crtalo binary as the render helper process.
pub(crate) const HELPER_ARG: &str = "--render-helper";

/// Per-tool budget for the probe's `pdfinfo -v`, `pdftocairo -v` and `pdftocairo -h`.
const TOOL_PROBE_DEADLINE: Duration = Duration::from_secs(10);
/// Budget for the sandbox self-check before any backend work.
const CANARY_DEADLINE: Duration = Duration::from_secs(10);

/// Entry point for the helper process: one request on stdin, one answer on stdout.
pub(crate) fn helper_main() -> i32 {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    run_stdio(stdin.lock(), &mut stdout.lock())
}

/// Reads one bounded request line, answers with one frame. Returns the process exit code: 0 for
/// any answer, including refusals; a crash or panic is what the host reports as `Crashed`.
pub(crate) fn run_stdio(input: impl BufRead, output: &mut impl Write) -> i32 {
    let answer = match read_request(input) {
        Ok(request) => dispatch(&request),
        Err(message) => Response::failure("bad_request", message),
    };
    let frame = protocol::encode_frame(&answer).unwrap_or_else(|_| {
        format!(
            "{}{{\"v\":1,\"ok\":false,\"error\":{{\"code\":\"internal\",\"message\":\"cannot encode answer\"}}}}\n",
            protocol::FRAME_PREFIX
        )
    });
    if output
        .write_all(frame.as_bytes())
        .and_then(|()| output.flush())
        .is_err()
    {
        return 1;
    }
    0
}

fn read_request(input: impl BufRead) -> Result<Request, String> {
    let mut line = Vec::new();
    input
        .take(protocol::MAX_REQUEST_BYTES as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|e| format!("cannot read request: {e}"))?;
    if line.len() > protocol::MAX_REQUEST_BYTES {
        return Err("request exceeds the size budget".to_owned());
    }
    while matches!(line.last(), Some(b'\n' | b'\r')) {
        line.pop();
    }
    protocol::decode_request(&line)
}

/// A private directory tree for one helper request: `root` holds the canary sentinel and
/// `scratch` is the only directory Poppler tools may write (and their HOME/XDG cache).
struct SandboxSession {
    root: PathBuf,
    scratch: PathBuf,
}

impl SandboxSession {
    fn new() -> Result<Self, BackendError> {
        sandbox::support()
            .map_err(|reason| unavailable(format!("render sandbox is not available: {reason}")))?;
        let root = std::env::temp_dir().join(format!(
            "crtalo-render-sandbox-{}",
            uuid::Uuid::new_v4().simple()
        ));
        super::create_private_dir(&root)
            .map_err(|e| unavailable(format!("cannot create sandbox directory: {e}")))?;
        let scratch = root.join("work");
        if let Err(e) = super::create_private_dir(&scratch) {
            let _ = std::fs::remove_dir_all(&root);
            return Err(unavailable(format!(
                "cannot create sandbox scratch directory: {e}"
            )));
        }
        let session = Self { root, scratch };
        let invocation = canary_invocation()?;
        canary::run(&invocation, &session.scratch, CANARY_DEADLINE)
            .map_err(|reason| unavailable(format!("render sandbox self-check failed: {reason}")))?;
        Ok(session)
    }

    fn scratch(&self) -> &Path {
        &self.scratch
    }
}

impl Drop for SandboxSession {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn canary_invocation() -> Result<canary::Invocation, BackendError> {
    let program = crate::process::this_program().map_err(|e| {
        unavailable(format!(
            "cannot locate crtalo executable for sandbox self-check: {e}"
        ))
    })?;
    #[cfg(test)]
    let invocation = canary::Invocation {
        program,
        args: [
            "--exact",
            "doc_import::render_host::tests::sandbox_canary_entry",
            "--nocapture",
            "--test-threads=1",
        ]
        .iter()
        .map(OsString::from)
        .collect(),
        envs: vec![(OsString::from(canary::CANARY_TEST_ENV), OsString::from("1"))],
    };
    #[cfg(not(test))]
    let invocation = canary::Invocation {
        program,
        args: vec![OsString::from(canary::CANARY_ARG)],
        envs: Vec::new(),
    };
    Ok(invocation)
}

fn unavailable(message: impl Into<String>) -> BackendError {
    BackendError {
        code: code::BACKEND_UNUSABLE,
        message: message.into(),
    }
}

fn dispatch(request: &Request) -> Response {
    let session = match SandboxSession::new() {
        Ok(session) => session,
        Err(e) => return backend_failure(&e),
    };
    let scratch = session.scratch();
    match request {
        Request::Probe { .. } => match poppler::probe(TOOL_PROBE_DEADLINE, scratch) {
            Ok(probed) => Response {
                renderer: Some(probed.renderer),
                features: Some(probed.features),
                ..ok_response()
            },
            Err(e) => backend_failure(&e),
        },
        Request::Render {
            unit,
            page,
            target,
            long_edge_px,
            clip,
            transparent,
            deadline_ms,
            input,
            out,
            ..
        } => match validate_render(unit, *long_edge_px, input, out) {
            Err(e) => backend_failure(&e),
            Ok((input, out)) => {
                let deadline = Duration::from_millis(*deadline_ms).min(MAX_DEADLINE);
                let job = Render {
                    input: &input,
                    page: *page,
                    target: *target,
                    long_edge_px: *long_edge_px,
                    clip: *clip,
                    transparent: *transparent,
                    out: &out,
                    deadline,
                };
                match poppler::render(&job, scratch) {
                    Err(e) => backend_failure(&e),
                    Ok(raster) => match poppler::check_png(&out) {
                        Err(e) => backend_failure(&e),
                        Ok((width, height)) => Response {
                            renderer: Some(raster.renderer),
                            unit: Some(unit.clone()),
                            page: Some(*page),
                            page_pt: Some(raster.page_pt),
                            scale: Some(raster.scale),
                            width: Some(width),
                            height: Some(height),
                            out: Some(out.to_string_lossy().into_owned()),
                            ..ok_response()
                        },
                    },
                }
            }
        },
    }
}

fn validate_render(
    unit: &str,
    long_edge_px: u32,
    input: &str,
    out: &str,
) -> Result<(std::path::PathBuf, std::path::PathBuf), BackendError> {
    let bad = |message: &str| BackendError {
        code: code::BAD_INPUT,
        message: message.to_owned(),
    };
    if unit.is_empty() || unit.len() > protocol::MAX_UNIT_BYTES {
        return Err(bad("unit key must be 1..=256 bytes"));
    }
    if long_edge_px == 0 || long_edge_px > MAX_LONG_EDGE_PX {
        return Err(bad("long edge is outside 1..=4096 px"));
    }
    let input = Path::new(input);
    if input.as_os_str().len() > protocol::MAX_PATH_BYTES || !input.is_absolute() {
        return Err(bad("input must be an absolute path"));
    }
    let meta = std::fs::metadata(input).map_err(|e| bad(&format!("input is unreadable: {e}")))?;
    if !meta.is_file() || meta.len() > MAX_INPUT_BYTES {
        return Err(bad("input must be a regular file within the size budget"));
    }
    let out = Path::new(out);
    if !out.is_absolute() || out.extension().and_then(|e| e.to_str()) != Some("png") {
        return Err(bad("output must be an absolute .png path"));
    }
    if out.symlink_metadata().is_ok() {
        return Err(bad("output path already exists"));
    }
    Ok((input.to_path_buf(), out.to_path_buf()))
}

fn ok_response() -> Response {
    Response {
        v: protocol::VERSION,
        ok: true,
        error: None,
        renderer: None,
        features: None,
        unit: None,
        page: None,
        page_pt: None,
        scale: None,
        width: None,
        height: None,
        out: None,
    }
}

fn backend_failure(error: &BackendError) -> Response {
    Response::failure(error.code, error.message.clone())
}
