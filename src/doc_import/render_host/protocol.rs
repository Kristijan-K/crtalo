//! Wire format between the render host and its helper.
//!
//! Request: one JSON object on the helper's stdin, newline terminated, at most `MAX_REQUEST_BYTES`.
//! Response: exactly one frame on stdout, `FRAME_PREFIX` followed by one JSON object. The helper
//! starts the frame on a fresh line; the host finds the prefix anywhere on a line, so stray output
//! from a library is ignored. A second frame, or none, is malformed.
//! Unknown fields are rejected in both directions so a version skew fails loudly.

use serde::{Deserialize, Serialize};

pub(crate) const VERSION: u32 = 1;
pub(crate) const FRAME_PREFIX: &str = "CRTALO-RPC/1 ";
pub(crate) const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// Stdout budget for one helper answer, including any stray lines.
pub(crate) const MAX_STDOUT_BYTES: usize = 256 * 1024;
pub(crate) const MAX_UNIT_BYTES: usize = 256;
pub(crate) const MAX_PATH_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Target {
    /// Whole page, opaque white background. Used for thumbnails and references.
    Thumbnail,
    /// Whole page, same as thumbnail; kept distinct so callers state intent.
    Reference,
    /// Only the selected objects on a transparent background. No backend can do this yet; the
    /// helper answers `unsupported_target` (see docs/next/smart-import-backends.md).
    Isolated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clip {
    /// Pixels, top-left origin, in the full-page raster at the requested long edge.
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Probe {
        v: u32,
    },
    Render {
        v: u32,
        /// Opaque unit key, echoed back so the host can match the answer.
        unit: String,
        /// 1-based page of the staged PDF.
        page: u32,
        target: Target,
        long_edge_px: u32,
        clip: Option<Clip>,
        transparent: bool,
        /// Helper-side budget. The helper stops its backend at this deadline.
        deadline_ms: u64,
        /// Absolute path of the host's private, read-only staged copy.
        input: String,
        /// Absolute path of a new `.png` inside the host's private directory.
        out: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// One answer. Success fields are present only for the operation that was asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Response {
    pub v: u32,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renderer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// Displayed page size in points (after /Rotate), `[width, height]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_pt: Option<[f64; 2]>,
    /// Pixels per point of the raster, exact as requested (`long_edge / longest side`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
}

impl Response {
    pub(crate) fn failure(code: &str, message: impl Into<String>) -> Self {
        Self {
            v: VERSION,
            ok: false,
            error: Some(ErrorBody {
                code: code.to_owned(),
                message: message.into(),
            }),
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
}

/// Why a stdout capture was not one valid answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameError {
    NoFrame,
    SeveralFrames,
    BadJson,
    BadVersion,
}

impl FrameError {
    pub(crate) fn detail(self) -> &'static str {
        match self {
            Self::NoFrame => "no response frame on stdout",
            Self::SeveralFrames => "more than one response frame on stdout",
            Self::BadJson => "response frame is not the expected JSON",
            Self::BadVersion => "response frame has an unsupported protocol version",
        }
    }
}

pub(crate) fn encode_request(request: &Request) -> serde_json::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(request)?;
    line.push(b'\n');
    Ok(line)
}

pub(crate) fn decode_request(line: &[u8]) -> Result<Request, String> {
    let request: Request = serde_json::from_slice(line).map_err(|e| e.to_string())?;
    let version = match &request {
        Request::Probe { v } | Request::Render { v, .. } => *v,
    };
    if version != VERSION {
        return Err(format!("unsupported request version {version}"));
    }
    Ok(request)
}

/// The helper's answer: a newline first, so the frame starts a line even after stray output
/// without a trailing newline.
pub(crate) fn encode_frame(response: &Response) -> serde_json::Result<String> {
    Ok(format!(
        "\n{FRAME_PREFIX}{}\n",
        serde_json::to_string(response)?
    ))
}

/// Finds the one frame. The prefix is recognised anywhere on a line, because a library can
/// write its own text without a newline before the helper's frame.
pub(crate) fn decode_frame(stdout: &[u8]) -> Result<Response, FrameError> {
    let text = String::from_utf8_lossy(stdout);
    let mut frames = text.lines().filter_map(|line| {
        line.find(FRAME_PREFIX)
            .map(|at| &line[at + FRAME_PREFIX.len()..])
    });
    let body = frames.next().ok_or(FrameError::NoFrame)?;
    if frames.next().is_some() {
        return Err(FrameError::SeveralFrames);
    }
    let response: Response = serde_json::from_str(body).map_err(|_| FrameError::BadJson)?;
    if response.v != VERSION {
        return Err(FrameError::BadVersion);
    }
    Ok(response)
}
