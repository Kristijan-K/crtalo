//! Helper side of the render RPC. The app runs this in a separate process (the lead wires
//! `helper_main` to a hidden argument of the crtalo binary); nothing here runs in the app process.
//!
//! The helper validates every request itself, because it is the process that touches files and
//! backends. It never trusts the host's checks to stand in for its own.

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use super::poppler::{self, BackendError, Render, code};
use super::protocol::{self, Request, Response};
use super::{MAX_DEADLINE, MAX_INPUT_BYTES, MAX_LONG_EDGE_PX};

/// Per-tool budget for the probe's `pdfinfo -v`, `pdftocairo -v` and `pdftocairo -h`.
const TOOL_PROBE_DEADLINE: Duration = Duration::from_secs(10);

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

fn dispatch(request: &Request) -> Response {
    match request {
        Request::Probe { .. } => match poppler::probe(TOOL_PROBE_DEADLINE) {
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
                match poppler::render(&job) {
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
