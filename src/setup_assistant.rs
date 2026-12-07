//! First-run setup assistant backend.
//!
//! This module produces plain, serialisable data for the setup UI: read-only
//! preflight checks for OpenCode, the external headless MCP service, its token
//! file and the OpenCode configuration, plus a preview of the MCP fragment and
//! exact manual setup steps.
//!
//! Design rules:
//!
//! - Nothing here runs at startup. The app only calls these functions when the
//!   setup UI asks for a report.
//! - Filesystem inspection is read-only. The OpenCode configuration is never
//!   written: the UI shows a fragment and manual merge steps, so JSONC comments
//!   and every unrelated setting are preserved.
//! - Network and process probes are opt-in through InspectionConfig::live.
//!   With the default LiveMode::None no process is started and no socket is
//!   opened, which is also what the tests use.
//! - A listening TCP port is not shown as connected. Ordinary inspect calls
//!   probe an MCP initialize WITHOUT the bearer token, and only report that
//!   authentication and identity are unverified. Sending the token is a separate
//!   action that requires AuthenticatedProbeConsent: the listener can then read
//!   the token from the Authorization header.
//! - The bearer token value never appears in a report, preview, error, log line
//!   or return type. The token file is only referenced through OpenCode's
//!   {file:...} mechanism.
//! - create_token is the only file write in this module. Its call site must
//!   pass a UserConsent obtained after an explicit person's approval. It never
//!   clobbers, refuses symlinks and unsafe files, creates with mode 0600, and
//!   returns metadata only.
//! - start_service is the only process spawn. Its call site must pass a
//!   StartConsent obtained after explicit approval. It requires an existing
//!   safe token, refuses a busy or private-editor port, binds loopback only,
//!   writes no config, logs no token, and is never called at startup.
//!
//! The module has no globals and holds no state, so every function is safe to
//! call from a worker thread. spawn_inspection is a convenience for the UI.
#![allow(dead_code)] // The setup UI is integrated separately; this is its public data layer.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

use crate::paths::{PathEnv, Platform};

/// The external headless service's documented default port.
pub const DEFAULT_EXTERNAL_PORT: u16 = 7332;
/// The editor's private MCP port. Chats must never be pointed at it.
pub const DEFAULT_EDITOR_PORT: u16 = 7331;
/// The MCP server name in OpenCode's configuration.
pub const SERVER_NAME: &str = "opendraw-headless";
/// The token file name inside the OpenDraw config folder.
pub const TOKEN_FILE_NAME: &str = "service-token";

const MAX_CONFIG_BYTES: u64 = 1_048_576;
const MAX_TOKEN_BYTES: u64 = 4096;
const MAX_HTTP_RESPONSE: usize = 1_048_576;
const CLI_TIMEOUT: Duration = Duration::from_secs(8);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const LOOPBACK: &str = "127.0.0.1";

// ---------------------------------------------------------------------------
// Environment and paths
// ---------------------------------------------------------------------------

/// Environment inputs, injectable so tests never read or write the real user
/// configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Environment {
    pub config_home: Option<PathBuf>,
    pub data_home: Option<PathBuf>,
    /// HOME, else USERPROFILE on Windows.
    pub home: Option<PathBuf>,
    /// OPENDRAW_HOME, the scratch root that moves every OpenDraw folder.
    pub opendraw_home: Option<PathBuf>,
    /// APPDATA (Windows).
    pub appdata: Option<PathBuf>,
    /// LOCALAPPDATA (Windows).
    pub localappdata: Option<PathBuf>,
    /// OPENCODE_CONFIG, when the person has set it.
    pub opencode_config: Option<PathBuf>,
    /// PATH, used to find the OpenCode CLI.
    pub path: Option<OsString>,
    /// The OpenDraw executable used in the start command.
    pub executable: Option<PathBuf>,
}

impl Environment {
    /// Reads the process environment only. No file, process or network access.
    pub fn current() -> Self {
        let paths = PathEnv::current();
        Self {
            config_home: paths.xdg_config_home,
            data_home: paths.xdg_data_home,
            home: paths.home,
            opendraw_home: paths.opendraw_home,
            appdata: paths.appdata,
            localappdata: paths.localappdata,
            opencode_config: std::env::var_os("OPENCODE_CONFIG")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            path: std::env::var_os("PATH"),
            executable: preferred_executable(),
        }
    }
}

/// The stable launcher when it is installed, else the running binary. Start commands and
/// instructions must never point at a build folder, so the launcher wins whenever it exists.
fn preferred_executable() -> Option<PathBuf> {
    let launcher = crate::paths::launcher_path();
    if launcher.is_file() {
        Some(launcher)
    } else {
        std::env::current_exe().ok()
    }
}

/// Resolved, absolute locations for the setup. They come from the paths module (see
/// `crate::paths`); no location is written here.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupPaths {
    /// OpenDraw's config folder, which holds the service token.
    pub config_home: PathBuf,
    /// OpenDraw's data folder, which holds the jobs folder.
    pub data_home: PathBuf,
    pub opencode_config_dir: PathBuf,
    /// In precedence order. The first existing file is the one inspected.
    pub opencode_config_candidates: Vec<PathBuf>,
    pub token_path: PathBuf,
    pub data_dir: PathBuf,
    pub executable: PathBuf,
}

impl SetupPaths {
    pub fn resolve(env: &Environment) -> Result<Self, String> {
        Self::resolve_for(env, Platform::current())
    }

    /// Resolves the setup folders for a given platform. The platform is a parameter so the
    /// Windows layout can be tested on any machine.
    pub fn resolve_for(env: &Environment, platform: Platform) -> Result<Self, String> {
        // The folders come from the paths module, so the setup and the app always agree on every
        // platform, including under OPENDRAW_HOME.
        let path_env = PathEnv {
            xdg_config_home: env.config_home.clone(),
            xdg_data_home: env.data_home.clone(),
            home: env.home.clone(),
            opendraw_home: env.opendraw_home.clone(),
            appdata: env.appdata.clone(),
            localappdata: env.localappdata.clone(),
            temp_dir: Some(std::env::temp_dir()),
            ..Default::default()
        };
        let dirs = crate::paths::resolve(&path_env, platform)?;
        let opencode_config_dir = dirs.opencode_config.clone();
        let mut candidates = Vec::new();
        if let Some(explicit) = &env.opencode_config {
            if !explicit.is_absolute() {
                return Err(format!(
                    "OPENCODE_CONFIG must be an absolute path, got {}",
                    explicit.display()
                ));
            }
            candidates.push(explicit.clone());
        }
        for name in ["opencode.jsonc", "opencode.json"] {
            let candidate = opencode_config_dir.join(name);
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        let executable = env
            .executable
            .clone()
            .unwrap_or_else(|| PathBuf::from("opendraw"));
        Ok(Self {
            token_path: dirs.config.join(TOKEN_FILE_NAME),
            data_dir: dirs.data.join("jobs"),
            config_home: dirs.config,
            data_home: dirs.data,
            opencode_config_dir,
            opencode_config_candidates: candidates,
            executable,
        })
    }

    /// The token reference OpenCode expands from the token file.
    pub fn token_reference(&self) -> String {
        format!("Bearer {{file:{}}}", self.token_path.display())
    }

    /// The MCP URL for an external service port.
    pub fn external_url(&self, port: u16) -> String {
        format!("http://{LOOPBACK}:{port}/mcp")
    }
}

// ---------------------------------------------------------------------------
// Status and check data
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ready,
    ActionNeeded,
    Insecure,
    Unknown,
    NotApplicable,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "READY",
            Self::ActionNeeded => "ACTION",
            Self::Insecure => "INSECURE",
            Self::Unknown => "UNKNOWN",
            Self::NotApplicable => "N/A",
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::Insecure => 4,
            Self::ActionNeeded => 3,
            Self::Unknown => 2,
            Self::Ready => 1,
            Self::NotApplicable => 0,
        }
    }

    pub fn is_blocking(self) -> bool {
        matches!(self, Self::Insecure | Self::ActionNeeded)
    }

    fn from_rank(rank: u8) -> Self {
        match rank {
            4 => Self::Insecure,
            3 => Self::ActionNeeded,
            2 => Self::Unknown,
            1 => Self::Ready,
            _ => Self::NotApplicable,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckId {
    Paths,
    OpenCodeCli,
    OpenCodeConfig,
    ServiceToken,
    TokenFolder,
    DataFolder,
    ExternalService,
    EditorService,
    LiveWindowAccess,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Check {
    pub id: CheckId,
    pub title: String,
    pub status: CheckStatus,
    pub summary: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
}

impl Check {
    fn new(id: CheckId, title: &str, status: CheckStatus, summary: impl Into<String>) -> Self {
        Self {
            id,
            title: title.to_owned(),
            status,
            summary: summary.into(),
            detail: None,
            hint: None,
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

// ---------------------------------------------------------------------------
// Token facts (metadata only, never the value)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenState {
    Missing,
    Valid,
    Insecure,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenIssue {
    Symlink,
    NotRegularFile,
    Permissions,
    InvalidContent,
    TooLarge,
    Unreadable,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenFacts {
    pub path: PathBuf,
    pub state: TokenState,
    pub issue: Option<TokenIssue>,
    pub reason: Option<String>,
    /// Truncated character count; safe to show.
    pub characters: Option<usize>,
    /// Unix mode, when it could be read.
    pub mode: Option<u32>,
}

impl TokenFacts {
    fn missing(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            state: TokenState::Missing,
            issue: None,
            reason: None,
            characters: None,
            mode: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Configuration inspection
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource {
    EnvironmentOverride,
    Existing,
    NewDefault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigFileKind {
    Missing,
    Regular,
    Symlink,
    Other,
    Unreadable,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigCandidate {
    pub path: PathBuf,
    pub kind: ConfigFileKind,
}

/// What the existing opendraw-headless server entry contains. Values that could
/// be secrets (the Authorization header) are reduced to booleans.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExistingServer {
    pub url: Option<String>,
    pub url_matches: bool,
    pub type_remote: bool,
    pub oauth_disabled: bool,
    pub codemode_disabled: bool,
    pub has_authorization: bool,
    pub uses_token_file: bool,
    pub token_file_matches: bool,
    pub protocol: Option<String>,
    pub protocol_matches: bool,
    pub exact_match: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigInspection {
    pub candidates: Vec<ConfigCandidate>,
    pub chosen: PathBuf,
    pub source: ConfigSource,
    pub preferred_new: PathBuf,
    pub exists: bool,
    pub is_symlink: bool,
    pub empty: bool,
    pub has_comments: bool,
    pub has_trailing_commas: bool,
    pub parse_error: Option<String>,
    pub existing_server: Option<ExistingServer>,
    pub matches_expected: bool,
}

// ---------------------------------------------------------------------------
// Setup preview
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupStep {
    pub title: String,
    pub body: String,
    /// A shell command the person can copy, when one applies.
    pub command: Option<String>,
    pub required: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupPreview {
    pub server_name: String,
    pub external_port: u16,
    pub editor_port: u16,
    pub url: String,
    /// The JSON(C) fragment to merge. It never contains a token value.
    pub fragment: String,
    pub config_path: PathBuf,
    pub config_source: ConfigSource,
    pub config_exists: bool,
    pub config_has_comments: bool,
    /// True when the configuration already exists and must be merged by hand.
    pub manual_merge_required: bool,
    /// True when the fragment can be used as a new file's whole content.
    pub fragment_is_complete_file: bool,
    pub token_path: PathBuf,
    pub steps: Vec<SetupStep>,
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------------------
// Service reachability (never inferred from a bare TCP connect)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum ServiceReachability {
    /// The loopback port refused a connection.
    NotListening,
    /// Something accepted a connection but did not identify as OpenDraw.
    PortOccupiedUnverified { reason: String },
    /// The listener requires a token, but this check sent none. Authentication
    /// and identity remain unverified.
    AuthenticationUnverified { reason: String },
    /// The consented authenticated check sent a token and the listener rejected
    /// it. Identity remains unverified.
    TokenRejected,
    /// A consented authenticated check sent a token and MCP initialize answered
    /// with serverInfo.name = opendraw-headless.
    Authenticated { server_name: String },
    /// The check could not finish (timeout, local error).
    Failed { reason: String },
}

impl ServiceReachability {
    pub fn is_authenticated(&self) -> bool {
        matches!(self, Self::Authenticated { .. })
    }
}

// ---------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Report {
    pub paths: Option<SetupPaths>,
    pub path_error: Option<String>,
    pub checks: Vec<Check>,
    pub token: Option<TokenFacts>,
    pub config: Option<ConfigInspection>,
    pub service_probe: Option<ServiceReachability>,
    /// True when the consented authenticated probe path ran with a safe token.
    /// False for ordinary checks and when no probe ran.
    pub probe_authenticated: bool,
    pub preview: Option<SetupPreview>,
    pub preview_error: Option<String>,
}

impl Report {
    pub fn overall(&self) -> CheckStatus {
        let rank = self
            .checks
            .iter()
            .map(|check| check.status.rank())
            .max()
            .unwrap_or(0);
        CheckStatus::from_rank(rank)
    }

    /// Plain lines for a terminal or a simple UI list.
    pub fn format_lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.checks.len() * 2 + 2);
        if let Some(error) = &self.path_error {
            lines.push(format!("ACTION  Setup paths: {error}"));
        }
        for check in &self.checks {
            lines.push(format!(
                "{:<8} {}: {}",
                check.status.label(),
                check.title,
                check.summary
            ));
            if let Some(detail) = &check.detail {
                lines.push(format!("         {detail}"));
            }
            if let Some(hint) = &check.hint {
                lines.push(format!("         -> {hint}"));
            }
        }
        if let Some(error) = &self.preview_error {
            lines.push(format!("ACTION  Setup preview: {error}"));
        }
        lines
    }

    pub fn to_text(&self) -> String {
        self.format_lines().join("\n")
    }
}

// ---------------------------------------------------------------------------
// JSONC reading (read-only; the file is never rewritten)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedJsonc {
    pub value: Value,
    pub has_comments: bool,
    pub has_trailing_commas: bool,
}

/// Parses JSONC for inspection only. Comments and trailing commas are accepted;
/// the original text is never modified on disk.
pub fn parse_jsonc(source: &str) -> Result<ParsedJsonc, String> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let stripped = strip_jsonc_comments(source)?;
    let (clean, has_trailing_commas) = strip_trailing_commas(&stripped.text);
    let value: Value = serde_json::from_str(&clean).map_err(|e| format!("invalid JSON: {e}"))?;
    Ok(ParsedJsonc {
        value,
        has_comments: stripped.has_comments,
        has_trailing_commas,
    })
}

struct StrippedComments {
    text: String,
    has_comments: bool,
}

fn strip_jsonc_comments(source: &str) -> Result<StrippedComments, String> {
    let bytes = source.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut has_comments = false;
    let mut in_string = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if in_string {
            out.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match byte {
            b'"' => {
                in_string = true;
                out.push(byte);
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                has_comments = true;
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                has_comments = true;
                i += 2;
                let mut closed = false;
                while i + 1 < bytes.len() {
                    if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        i += 2;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err("unterminated block comment".into());
                }
            }
            _ => {
                out.push(byte);
                i += 1;
            }
        }
    }
    let text = String::from_utf8(out).map_err(|_| "configuration is not valid UTF-8".to_owned())?;
    Ok(StrippedComments { text, has_comments })
}

fn strip_trailing_commas(source: &str) -> (String, bool) {
    let bytes = source.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut has_trailing = false;
    let mut in_string = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if in_string {
            out.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if byte == b'"' {
            in_string = true;
            out.push(byte);
            i += 1;
            continue;
        }
        if byte == b',' {
            let mut next = i + 1;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if next < bytes.len() && matches!(bytes[next], b'}' | b']') {
                has_trailing = true;
                i += 1;
                continue;
            }
        }
        out.push(byte);
        i += 1;
    }
    (String::from_utf8_lossy(&out).into_owned(), has_trailing)
}

// ---------------------------------------------------------------------------
// Filesystem facts
// ---------------------------------------------------------------------------

fn file_kind(path: &Path) -> (ConfigFileKind, Option<Metadata>) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => (ConfigFileKind::Symlink, Some(meta)),
        Ok(meta) if meta.is_file() => (ConfigFileKind::Regular, Some(meta)),
        Ok(meta) => (ConfigFileKind::Other, Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (ConfigFileKind::Missing, None)
        }
        Err(_) => (ConfigFileKind::Unreadable, None),
    }
}

#[cfg(unix)]
fn mode_of(meta: &Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn mode_of(_meta: &Metadata) -> Option<u32> {
    None
}

/// The note that stands in for a Unix mode in the token checks. Windows has no mode bits here, so the user
/// profile's permissions protect the token folder and file instead.
pub const WINDOWS_PROFILE_NOTE: &str = "Windows: protected by your user profile's permissions";

/// Whether a token file or folder is private enough: no bit in `forbidden` may be set. Without a mode (Windows)
/// the check passes, because the per-user profile is what keeps the file private there.
fn mode_is_private(mode: Option<u32>, forbidden: u32) -> bool {
    mode.is_none_or(|mode| mode & forbidden == 0)
}

/// How a privacy check is described to the person: the checked mode on Unix, or the Windows profile note.
fn privacy_label(mode: Option<u32>) -> &'static str {
    match mode {
        Some(_) => "owner-only",
        None => WINDOWS_PROFILE_NOTE,
    }
}

fn inspect_config(paths: &SetupPaths, env: &Environment, external_port: u16) -> ConfigInspection {
    let preferred_new = paths.opencode_config_dir.join("opencode.json");
    let candidates: Vec<ConfigCandidate> = paths
        .opencode_config_candidates
        .iter()
        .map(|path| ConfigCandidate {
            path: path.clone(),
            kind: file_kind(path).0,
        })
        .collect();
    let (chosen, source) = if let Some(explicit) = &env.opencode_config {
        (explicit.clone(), ConfigSource::EnvironmentOverride)
    } else if let Some(candidate) = candidates
        .iter()
        .find(|c| c.kind != ConfigFileKind::Missing)
    {
        (candidate.path.clone(), ConfigSource::Existing)
    } else {
        (preferred_new.clone(), ConfigSource::NewDefault)
    };

    let (kind, meta) = file_kind(&chosen);
    let exists = kind != ConfigFileKind::Missing;
    let is_symlink = kind == ConfigFileKind::Symlink;
    let mut inspection = ConfigInspection {
        candidates,
        chosen,
        source,
        preferred_new,
        exists,
        is_symlink,
        empty: false,
        has_comments: false,
        has_trailing_commas: false,
        parse_error: None,
        existing_server: None,
        matches_expected: false,
    };
    if !exists {
        return inspection;
    }
    if kind == ConfigFileKind::Unreadable {
        inspection.parse_error = Some("the file could not be read".into());
        return inspection;
    }
    if kind == ConfigFileKind::Other {
        inspection.parse_error = Some("the path is not a regular file".into());
        return inspection;
    }
    if meta.as_ref().is_some_and(|m| m.len() > MAX_CONFIG_BYTES) {
        inspection.parse_error = Some(format!(
            "the file is larger than {} KiB and was not read",
            MAX_CONFIG_BYTES / 1024
        ));
        return inspection;
    }
    let source_text = match fs::read_to_string(&inspection.chosen) {
        Ok(text) => text,
        Err(error) => {
            inspection.parse_error = Some(format!("cannot read the file: {error}"));
            return inspection;
        }
    };
    inspection.empty = source_text.trim().is_empty();
    if inspection.empty {
        return inspection;
    }
    match parse_jsonc(&source_text) {
        Ok(parsed) => {
            inspection.has_comments = parsed.has_comments;
            inspection.has_trailing_commas = parsed.has_trailing_commas;
            let expected_url = paths.external_url(external_port);
            let expected_auth = paths.token_reference();
            inspection.existing_server =
                existing_server(&parsed.value, &expected_url, &expected_auth);
            inspection.matches_expected = inspection
                .existing_server
                .as_ref()
                .is_some_and(|server| server.exact_match && server.protocol_matches);
        }
        Err(error) => inspection.parse_error = Some(error),
    }
    inspection
}

fn existing_server(
    root: &Value,
    expected_url: &str,
    expected_auth: &str,
) -> Option<ExistingServer> {
    let entry = root.get("mcp")?.get("servers")?.get(SERVER_NAME)?;
    let object = entry.as_object()?;
    let url = object.get("url").and_then(Value::as_str).map(str::to_owned);
    let auth = object
        .get("headers")
        .and_then(Value::as_object)
        .and_then(|headers| headers.get("Authorization"))
        .and_then(Value::as_str);
    let token_file_matches = auth == Some(expected_auth);
    let uses_token_file = auth.is_some_and(|value| {
        let trimmed = value.trim_start();
        trimmed.starts_with("Bearer {file:") || trimmed.starts_with("{file:")
    });
    let type_remote = object.get("type").and_then(Value::as_str) == Some("remote");
    let oauth_disabled = object.get("oauth").and_then(Value::as_bool) == Some(false);
    let codemode_disabled = object.get("codemode").and_then(Value::as_bool) == Some(false);
    let protocol = object
        .get("protocol")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let protocol_matches = protocol.as_deref().is_none_or(|p| p == "legacy");
    let url_matches = url.as_deref() == Some(expected_url);
    let exact_match =
        url_matches && token_file_matches && type_remote && oauth_disabled && codemode_disabled;
    Some(ExistingServer {
        url,
        url_matches,
        type_remote,
        oauth_disabled,
        codemode_disabled,
        has_authorization: auth.is_some(),
        uses_token_file,
        token_file_matches,
        protocol,
        protocol_matches,
        exact_match,
    })
}

fn inspect_token(path: &Path) -> TokenFacts {
    let (kind, meta) = file_kind(path);
    let mode = meta.as_ref().and_then(mode_of);
    match kind {
        ConfigFileKind::Missing => TokenFacts::missing(path),
        ConfigFileKind::Unreadable => TokenFacts {
            path: path.to_path_buf(),
            state: TokenState::Unreadable,
            issue: Some(TokenIssue::Unreadable),
            reason: Some("the file could not be inspected".into()),
            characters: None,
            mode,
        },
        ConfigFileKind::Symlink => insecure_token(
            path,
            TokenIssue::Symlink,
            "it is a symbolic link; the service refuses token symlinks",
            mode,
        ),
        ConfigFileKind::Other => insecure_token(
            path,
            TokenIssue::NotRegularFile,
            "it is not a regular file",
            mode,
        ),
        ConfigFileKind::Regular => {
            if let Some(mode) = mode
                && mode & 0o077 != 0
            {
                return insecure_token(
                    path,
                    TokenIssue::Permissions,
                    &format!("mode {mode:04o} lets group or others read it; it must be 0600"),
                    Some(mode),
                );
            }
            if meta.as_ref().is_some_and(|m| m.len() > MAX_TOKEN_BYTES) {
                return insecure_token(
                    path,
                    TokenIssue::TooLarge,
                    "the file is unexpectedly large",
                    mode,
                );
            }
            match read_token_characters(path) {
                Ok(characters) => TokenFacts {
                    path: path.to_path_buf(),
                    state: TokenState::Valid,
                    issue: None,
                    reason: None,
                    characters: Some(characters),
                    mode,
                },
                Err(reason) => insecure_token(path, TokenIssue::InvalidContent, &reason, mode),
            }
        }
    }
}

fn insecure_token(path: &Path, issue: TokenIssue, reason: &str, mode: Option<u32>) -> TokenFacts {
    TokenFacts {
        path: path.to_path_buf(),
        state: TokenState::Insecure,
        issue: Some(issue),
        reason: Some(reason.to_owned()),
        characters: None,
        mode,
    }
}

fn read_token_characters(path: &Path) -> Result<usize, String> {
    let file = fs::File::open(path).map_err(|e| format!("cannot read the token: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_TOKEN_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read the token: {e}"))?;
    if bytes.len() as u64 > MAX_TOKEN_BYTES {
        return Err("the file is unexpectedly large".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "the file is not valid UTF-8".to_owned())?;
    validate_token_text(text.trim())
}

/// Reads the token for a live probe. The value is dropped after the call and is
/// never put into a report.
fn read_token_value(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn validate_token_text(token: &str) -> Result<usize, String> {
    let characters = token.chars().count();
    if !(32..=512).contains(&characters) || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("expected 32-512 printable non-space ASCII characters".into());
    }
    Ok(characters)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirState {
    Missing,
    Private,
    NotDirectory,
    Insecure,
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DirFacts {
    state: DirState,
    mode: Option<u32>,
    reason: Option<String>,
}

fn inspect_directory(path: &Path, strict_private: bool) -> DirFacts {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return DirFacts {
                state: DirState::Missing,
                mode: None,
                reason: None,
            };
        }
        Err(_) => {
            return DirFacts {
                state: DirState::Unreadable,
                mode: None,
                reason: Some("the folder could not be inspected".into()),
            };
        }
    };
    let mode = mode_of(&meta);
    if meta.file_type().is_symlink() {
        return DirFacts {
            state: DirState::Insecure,
            mode,
            reason: Some("it is a symbolic link".into()),
        };
    }
    if !meta.is_dir() {
        return DirFacts {
            state: DirState::NotDirectory,
            mode,
            reason: Some("it is a file, not a directory".into()),
        };
    }
    let forbidden = if strict_private { 0o077 } else { 0o022 };
    if let Some(mode) = mode
        && mode & forbidden != 0
    {
        return DirFacts {
            state: DirState::Insecure,
            mode: Some(mode),
            reason: Some(if strict_private {
                format!("mode {mode:04o} lets group or others access it; it must be 0700")
            } else {
                format!("mode {mode:04o} is group- or world-writable; it must not be")
            }),
        };
    }
    DirFacts {
        state: DirState::Private,
        mode,
        reason: None,
    }
}

// ---------------------------------------------------------------------------
// Opt-in live probes
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveMode {
    None,
    Cli,
    Endpoint,
    Both,
}

impl LiveMode {
    fn cli(self) -> bool {
        matches!(self, Self::Cli | Self::Both)
    }

    fn endpoint(self) -> bool {
        matches!(self, Self::Endpoint | Self::Both)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs one command with a timeout. Tests inject a fake.
pub trait CommandRunner {
    fn run(
        &self,
        program: &Path,
        args: &[&str],
        timeout: Duration,
    ) -> Result<CommandOutput, String>;
}

/// The real process runner. Only used when LiveMode asks for it.
pub struct SystemCommandRunner;

impl CommandRunner for SystemCommandRunner {
    fn run(
        &self,
        program: &Path,
        args: &[&str],
        timeout: Duration,
    ) -> Result<CommandOutput, String> {
        let mut command = std::process::Command::new(program);
        command.args(args);
        let output = crate::ai::output_with_timeout(&mut command, timeout)
            .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
        Ok(CommandOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Performs an MCP initialize against a loopback port. Tests inject a fake.
///
/// token is Some only from inspect_authenticated after separate consent; then
/// it is used for the Authorization header and the listener can read it. The
/// ordinary inspect path always passes None.
pub trait EndpointProbe {
    fn probe(
        &self,
        host: &str,
        port: u16,
        token: Option<&str>,
        timeout: Duration,
    ) -> ServiceReachability;
}

/// The real loopback probe. Private so callers must go through inspect (no
/// token) or inspect_authenticated (consent, token may be exposed).
struct SystemEndpointProbe;

impl EndpointProbe for SystemEndpointProbe {
    fn probe(
        &self,
        host: &str,
        port: u16,
        token: Option<&str>,
        timeout: Duration,
    ) -> ServiceReachability {
        if host != LOOPBACK {
            return ServiceReachability::Failed {
                reason: format!("refusing to probe non-loopback host {host}"),
            };
        }
        if let Some(token) = token
            && !token.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return ServiceReachability::Failed {
                reason: "the token cannot be sent in an HTTP header".into(),
            };
        }
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = match std::net::TcpStream::connect_timeout(&address, timeout) {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::AddrNotAvailable
                ) =>
            {
                return ServiceReachability::NotListening;
            }
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                return ServiceReachability::PortOccupiedUnverified {
                    reason: "the TCP connection timed out; the port did not answer".into(),
                };
            }
            Err(error) => {
                return ServiceReachability::Failed {
                    reason: format!("cannot check {LOOPBACK}:{port}: {error}"),
                };
            }
        };
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "opendraw-setup-check", "version": "0"}
            }
        })
        .to_string();
        let mut request = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(token) = token {
            request.push_str("Authorization: Bearer ");
            request.push_str(token);
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        request.push_str(&body);
        if stream
            .write_all(request.as_bytes())
            .and_then(|()| stream.flush())
            .is_err()
        {
            return ServiceReachability::PortOccupiedUnverified {
                reason: "the port accepted a connection but not the MCP request".into(),
            };
        }
        use std::io::{BufRead, BufReader};
        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        if reader.read_line(&mut status_line).is_err() {
            return ServiceReachability::PortOccupiedUnverified {
                reason: "the port accepted a connection but did not answer HTTP".into(),
            };
        }
        let Some(status) = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
        else {
            return ServiceReachability::PortOccupiedUnverified {
                reason: "the port accepted a connection but did not answer HTTP".into(),
            };
        };
        let mut content_length = None;
        let mut header_bytes = 0_usize;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    header_bytes += line.len();
                    if header_bytes > 65_536 || line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        content_length = value.trim().parse::<usize>().ok();
                    }
                }
                Err(_) => {
                    return ServiceReachability::PortOccupiedUnverified {
                        reason: "the port accepted a connection but the HTTP headers timed out"
                            .into(),
                    };
                }
            }
        }
        if status == 401 || status == 403 {
            return if token.is_some() {
                ServiceReachability::TokenRejected
            } else {
                ServiceReachability::AuthenticationUnverified {
                    reason: format!("HTTP {status} without a token"),
                }
            };
        }
        if !(200..300).contains(&status) {
            return ServiceReachability::PortOccupiedUnverified {
                reason: format!("HTTP {status} from the MCP port"),
            };
        }
        let limit = content_length.unwrap_or(MAX_HTTP_RESPONSE);
        if limit > MAX_HTTP_RESPONSE {
            return ServiceReachability::PortOccupiedUnverified {
                reason: "the MCP response was too large".into(),
            };
        }
        let mut text = String::new();
        if reader.take(limit as u64).read_to_string(&mut text).is_err() {
            return ServiceReachability::PortOccupiedUnverified {
                reason: "the port accepted a connection but the MCP response could not be read"
                    .into(),
            };
        }
        match mcp_server_name(&text) {
            Some(name) if name == SERVER_NAME => {
                ServiceReachability::Authenticated { server_name: name }
            }
            Some(name) => ServiceReachability::PortOccupiedUnverified {
                reason: format!("the MCP port answered as {}", one_line(&name)),
            },
            None => ServiceReachability::PortOccupiedUnverified {
                reason: "the port answered HTTP but not with an MCP initialize result".into(),
            },
        }
    }
}

/// Reads serverInfo.name from a JSON or SSE MCP response.
fn mcp_server_name(body: &str) -> Option<String> {
    for line in body.lines() {
        let candidate = line.strip_prefix("data:").unwrap_or(line).trim();
        if candidate.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(candidate) else {
            continue;
        };
        let Some(name) = value
            .get("result")
            .and_then(|result| result.get("serverInfo"))
            .and_then(|info| info.get("name"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        return Some(name.to_owned());
    }
    None
}

// ---------------------------------------------------------------------------
// Inspection
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectionConfig {
    pub editor_port: u16,
    pub external_port: u16,
    /// Explicit OpenCode executable; otherwise PATH is searched.
    pub opencode_program: Option<PathBuf>,
    /// The switch for process and network probes. Endpoint probes started by
    /// inspect/inspect_with are always unauthenticated; sending the token needs
    /// inspect_authenticated and AuthenticatedProbeConsent.
    pub live: LiveMode,
}

impl Default for InspectionConfig {
    fn default() -> Self {
        Self {
            editor_port: DEFAULT_EDITOR_PORT,
            external_port: DEFAULT_EXTERNAL_PORT,
            opencode_program: None,
            live: LiveMode::None,
        }
    }
}

/// Explicit approval for the one probe that sends the bearer token.
///
/// The process listening on the target loopback port can read the token from
/// the Authorization header. Construct this only after the person has approved
/// that specific exposure. Ordinary inspect calls never construct it and never
/// send a token.
#[derive(Clone, Copy, Debug)]
pub struct AuthenticatedProbeConsent(());

impl AuthenticatedProbeConsent {
    /// Call only after a separate, explicit approval to send the token to the
    /// loopback listener.
    pub fn after_explicit_approval() -> Self {
        Self(())
    }
}

/// Read-only inspection with ordinary live probes.
///
/// This never sends the bearer token. A live endpoint probe performs an
/// unauthenticated MCP initialize; a listener that asks for authentication is
/// reported as AuthenticationUnverified, never as connected.
pub fn inspect(env: &Environment, config: &InspectionConfig) -> Report {
    let command = SystemCommandRunner;
    let endpoint = SystemEndpointProbe;
    let command = if config.live.cli() {
        Some(&command as &dyn CommandRunner)
    } else {
        None
    };
    let endpoint = if config.live.endpoint() {
        Some(&endpoint as &dyn EndpointProbe)
    } else {
        None
    };
    inspect_impl(env, config, command, endpoint, false)
}

/// Inspect with injected ordinary probes. Probes are still ignored unless
/// InspectionConfig::live enables them, and this path never sends a token.
pub fn inspect_with(
    env: &Environment,
    config: &InspectionConfig,
    command: Option<&dyn CommandRunner>,
    endpoint: Option<&dyn EndpointProbe>,
) -> Report {
    inspect_impl(env, config, command, endpoint, false)
}

/// Inspection with the separate authenticated probe.
///
/// This sends the bearer token to whatever process listens on the configured
/// loopback port before it can prove its identity. Use it only after an
/// explicit approval for that exposure. Even then, Ready is reported only when
/// MCP initialize answers with serverInfo.name = opendraw-headless. If the token
/// is missing or unsafe, no probe is sent.
pub fn inspect_authenticated(
    env: &Environment,
    config: &InspectionConfig,
    _consent: AuthenticatedProbeConsent,
) -> Report {
    let command = SystemCommandRunner;
    let endpoint = SystemEndpointProbe;
    let command = if config.live.cli() {
        Some(&command as &dyn CommandRunner)
    } else {
        None
    };
    let endpoint = if config.live.endpoint() {
        Some(&endpoint as &dyn EndpointProbe)
    } else {
        None
    };
    inspect_impl(env, config, command, endpoint, true)
}

/// The injectable form of inspect_authenticated, for tests and integrations.
pub fn inspect_authenticated_with(
    env: &Environment,
    config: &InspectionConfig,
    _consent: AuthenticatedProbeConsent,
    command: Option<&dyn CommandRunner>,
    endpoint: Option<&dyn EndpointProbe>,
) -> Report {
    inspect_impl(env, config, command, endpoint, true)
}

fn inspect_impl(
    env: &Environment,
    config: &InspectionConfig,
    command: Option<&dyn CommandRunner>,
    endpoint: Option<&dyn EndpointProbe>,
    authenticate: bool,
) -> Report {
    let command = if config.live.cli() { command } else { None };
    let endpoint = if config.live.endpoint() {
        endpoint
    } else {
        None
    };
    let paths = match SetupPaths::resolve(env) {
        Ok(paths) => paths,
        Err(error) => {
            return Report {
                paths: None,
                path_error: Some(error.clone()),
                checks: vec![
                    Check::new(
                        CheckId::Paths,
                        "Setup paths",
                        CheckStatus::ActionNeeded,
                        "Cannot resolve the OpenDraw and OpenCode folders.",
                    )
                    .detail(error)
                    .hint("Set HOME, or absolute XDG_CONFIG_HOME and XDG_DATA_HOME paths."),
                ],
                token: None,
                config: None,
                service_probe: None,
                probe_authenticated: false,
                preview: None,
                preview_error: None,
            };
        }
    };

    let token = inspect_token(&paths.token_path);
    let inspection = inspect_config(&paths, env, config.external_port);
    let token_dir = inspect_directory(
        paths.token_path.parent().unwrap_or_else(|| Path::new(".")),
        false,
    );

    let mut checks = vec![
        cli_check(env, config.opencode_program.as_deref(), command),
        config_check(&inspection),
        token_check(&token),
        token_folder_check(&paths, &token_dir),
        data_folder_check(&paths),
    ];

    let mut service_probe = None;
    let service = if endpoint.is_some() {
        let (check, probe) = probe_service(&paths, config, &token, endpoint, authenticate);
        service_probe = probe;
        check
    } else {
        service_offline_check(&paths, config)
    };
    let probe_authenticated = authenticate && service_probe.is_some();
    checks.push(service);
    checks.push(editor_check(config));
    checks.push(live_window_check());

    let mut report = Report {
        paths: Some(paths),
        path_error: None,
        checks,
        token: Some(token),
        config: Some(inspection),
        service_probe,
        probe_authenticated,
        preview: None,
        preview_error: None,
    };
    let preview_paths = report.paths.clone().expect("paths were just resolved");
    let preview_config = report.config.as_ref().expect("config was inspected");
    let preview_token = report.token.as_ref().expect("token was inspected");
    match preview_for(&preview_paths, preview_config, preview_token, env, config) {
        Ok(preview) => report.preview = Some(preview),
        Err(error) => report.preview_error = Some(error),
    }
    report
}

/// Spawns the ordinary blocking inspection on a worker thread.
pub fn spawn_inspection(
    env: Environment,
    config: InspectionConfig,
) -> Result<std::thread::JoinHandle<Report>, String> {
    std::thread::Builder::new()
        .name("opendraw-setup-inspection".into())
        .spawn(move || inspect(&env, &config))
        .map_err(|error| format!("cannot start the setup inspection thread: {error}"))
}

/// Spawns the consented authenticated inspection on a worker thread.
pub fn spawn_authenticated_inspection(
    env: Environment,
    config: InspectionConfig,
    consent: AuthenticatedProbeConsent,
) -> Result<std::thread::JoinHandle<Report>, String> {
    std::thread::Builder::new()
        .name("opendraw-setup-authenticated-inspection".into())
        .spawn(move || inspect_authenticated(&env, &config, consent))
        .map_err(|error| format!("cannot start the authenticated setup check thread: {error}"))
}

fn cli_check(
    env: &Environment,
    explicit: Option<&Path>,
    command: Option<&dyn CommandRunner>,
) -> Check {
    let program = explicit
        .map(Path::to_path_buf)
        .or_else(|| find_program(env.path.as_deref(), "opencode"));
    let Some(program) = program else {
        return Check::new(
            CheckId::OpenCodeCli,
            "OpenCode CLI",
            CheckStatus::ActionNeeded,
            "The opencode command was not found on PATH.",
        )
        .hint("Install the OpenCode CLI, then open a new terminal or set PATH.");
    };
    let detail = program.display().to_string();
    let Some(command) = command else {
        return Check::new(
            CheckId::OpenCodeCli,
            "OpenCode CLI",
            CheckStatus::Ready,
            "Found the OpenCode CLI on PATH.",
        )
        .detail(detail)
        .hint("Run the live check to ask it for its version.");
    };
    match command.run(&program, &["--version"], CLI_TIMEOUT) {
        Ok(output) if output.success => {
            let version = one_line(&output.stdout);
            Check::new(
                CheckId::OpenCodeCli,
                "OpenCode CLI",
                CheckStatus::Ready,
                "OpenCode answered --version.",
            )
            .detail(if version.is_empty() {
                detail
            } else {
                format!("{detail} ({version})")
            })
        }
        Ok(output) => {
            let reason = one_line(&output.stderr);
            Check::new(
                CheckId::OpenCodeCli,
                "OpenCode CLI",
                CheckStatus::ActionNeeded,
                "The OpenCode CLI was found but --version failed.",
            )
            .detail(if reason.is_empty() { detail } else { reason })
            .hint("Run opencode --version in a terminal and fix the reported error.")
        }
        Err(error) => Check::new(
            CheckId::OpenCodeCli,
            "OpenCode CLI",
            CheckStatus::ActionNeeded,
            "The OpenCode CLI could not be run.",
        )
        .detail(error)
        .hint("Run opencode --version in a terminal and fix the reported error."),
    }
}

fn config_check(config: &ConfigInspection) -> Check {
    let path = config.chosen.display().to_string();
    let comments = if config.has_comments {
        " The file uses JSONC comments, so merge the preview by hand."
    } else {
        ""
    };
    if !config.exists {
        return Check::new(
            CheckId::OpenCodeConfig,
            "OpenCode configuration",
            CheckStatus::ActionNeeded,
            "No OpenCode configuration file exists yet.",
        )
        .detail(path)
        .hint("Create the file with the previewed MCP fragment.");
    }
    if let Some(error) = &config.parse_error {
        return Check::new(
            CheckId::OpenCodeConfig,
            "OpenCode configuration",
            CheckStatus::ActionNeeded,
            "The OpenCode configuration could not be read safely.",
        )
        .detail(format!("{path}: {error}"))
        .hint("Fix the file by hand; OpenDraw will not rewrite it.");
    }
    if config.empty {
        return Check::new(
            CheckId::OpenCodeConfig,
            "OpenCode configuration",
            CheckStatus::ActionNeeded,
            "The OpenCode configuration file is empty.",
        )
        .detail(path)
        .hint("Use the previewed fragment as the file's content, or merge it by hand.");
    }
    match &config.existing_server {
        Some(server) if server.exact_match && server.protocol_matches => Check::new(
            CheckId::OpenCodeConfig,
            "OpenCode configuration",
            CheckStatus::Ready,
            format!("{SERVER_NAME} is already configured."),
        )
        .detail(path),
        Some(server) => {
            let mut problems = Vec::new();
            if !server.url_matches {
                problems.push(match &server.url {
                    Some(url) => format!("url is {url} instead of the external service URL"),
                    None => "url is missing".to_owned(),
                });
            }
            if !server.type_remote {
                problems.push("type is not remote".to_owned());
            }
            if !server.oauth_disabled {
                problems.push("oauth is not false".to_owned());
            }
            if !server.codemode_disabled {
                problems.push("codemode is not false".to_owned());
            }
            if !server.token_file_matches {
                problems
                    .push("Authorization is not the expected Bearer {file:...} reference".into());
            }
            if !server.protocol_matches {
                problems.push(format!(
                    "protocol is {:?}; the preview uses legacy",
                    server.protocol.as_deref().unwrap_or("")
                ));
            }
            let base = format!(
                "{SERVER_NAME} exists but does not match: {}.",
                problems.join("; ")
            );
            if !server.uses_token_file && server.has_authorization {
                return Check::new(
                    CheckId::OpenCodeConfig,
                    "OpenCode configuration",
                    CheckStatus::Insecure,
                    format!("{base} It may contain a literal token."),
                )
                .detail(format!("{path}{comments}"))
                .hint("Replace the literal token with the previewed {file:...} reference, then rotate the token if it was exposed.");
            }
            Check::new(
                CheckId::OpenCodeConfig,
                "OpenCode configuration",
                CheckStatus::ActionNeeded,
                base,
            )
            .detail(format!("{path}{comments}"))
            .hint("Merge the previewed fragment by hand; OpenDraw will not edit this file.")
        }
        None => Check::new(
            CheckId::OpenCodeConfig,
            "OpenCode configuration",
            CheckStatus::ActionNeeded,
            format!("{SERVER_NAME} is not configured yet."),
        )
        .detail(format!("{path}{comments}"))
        .hint(if config.has_comments {
            "Merge the previewed fragment by hand so comments and other settings are preserved."
        } else {
            "Merge the previewed mcp.servers entry into the file."
        }),
    }
}

fn token_check(token: &TokenFacts) -> Check {
    let path = token.path.display().to_string();
    match token.state {
        TokenState::Valid => Check::new(
            CheckId::ServiceToken,
            "Service token",
            CheckStatus::Ready,
            "A private token file is ready.",
        )
        .detail(format!(
            "{} (regular file, {}, {} characters)",
            path,
            privacy_label(token.mode),
            token.characters.unwrap_or(0)
        )),
        TokenState::Missing => Check::new(
            CheckId::ServiceToken,
            "Service token",
            CheckStatus::ActionNeeded,
            "The external service token has not been created.",
        )
        .detail(path)
        .hint("Create it with the step in the setup preview; it is never shown or reused from another machine."),
        TokenState::Insecure => Check::new(
            CheckId::ServiceToken,
            "Service token",
            CheckStatus::Insecure,
            "The token file is not safe to use.",
        )
        .detail(format!(
            "{}: {}",
            path,
            token.reason.as_deref().unwrap_or("unknown problem")
        ))
        .hint(match token.issue {
            Some(TokenIssue::Permissions) => "Run chmod 600 on the file. Do not create a new token unless you also update OpenCode.",
            Some(TokenIssue::Symlink) | Some(TokenIssue::NotRegularFile) => "Do not overwrite it automatically. Decide what to do with the existing path, move it aside, then create a fresh token.",
            _ => "Move the unusable file aside yourself, then create a fresh token.",
        }),
        TokenState::Unreadable => Check::new(
            CheckId::ServiceToken,
            "Service token",
            CheckStatus::ActionNeeded,
            "The token file could not be read.",
        )
        .detail(format!(
            "{}: {}",
            path,
            token.reason.as_deref().unwrap_or("unknown problem")
        ))
        .hint("Check the file's owner and permissions; it must be a regular file readable by you."),
    }
}

fn token_folder_check(paths: &SetupPaths, facts: &DirFacts) -> Check {
    let folder = paths
        .token_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let path = folder.display().to_string();
    match facts.state {
        DirState::Private => Check::new(
            CheckId::TokenFolder,
            "Token folder",
            CheckStatus::Ready,
            "The token folder is private.",
        )
        .detail(match facts.mode {
            Some(_) => path,
            None => format!("{path} ({WINDOWS_PROFILE_NOTE})"),
        }),
        DirState::Missing => Check::new(
            CheckId::TokenFolder,
            "Token folder",
            CheckStatus::ActionNeeded,
            "The token folder does not exist yet.",
        )
        .detail(path)
        .hint("The preview creates it privately (mode 0700) before writing the token."),
        DirState::Insecure | DirState::NotDirectory => Check::new(
            CheckId::TokenFolder,
            "Token folder",
            CheckStatus::Insecure,
            "The token folder is not private.",
        )
        .detail(format!(
            "{}: {}",
            path,
            facts.reason.as_deref().unwrap_or("unsafe folder")
        ))
        .hint("Make it a real directory that group and others cannot write; chmod 700 is a safe choice."),
        DirState::Unreadable => Check::new(
            CheckId::TokenFolder,
            "Token folder",
            CheckStatus::ActionNeeded,
            "The token folder could not be inspected.",
        )
        .detail(path)
        .hint("Check its owner and permissions."),
    }
}

fn data_folder_check(paths: &SetupPaths) -> Check {
    let path = paths.data_dir.display().to_string();
    match inspect_directory(&paths.data_dir, true).state {
        DirState::Private => Check::new(
            CheckId::DataFolder,
            "Job data folder",
            CheckStatus::Ready,
            "The service's job folder is private.",
        )
        .detail(path),
        DirState::Missing => Check::new(
            CheckId::DataFolder,
            "Job data folder",
            CheckStatus::Ready,
            "The service creates this folder privately on first start.",
        )
        .detail(path),
        DirState::Insecure | DirState::NotDirectory => Check::new(
            CheckId::DataFolder,
            "Job data folder",
            CheckStatus::Insecure,
            "The service's job folder is not private.",
        )
        .detail(path)
        .hint("Move the data aside or fix its permissions (mode 0700); the service refuses an unsafe folder."),
        DirState::Unreadable => Check::new(
            CheckId::DataFolder,
            "Job data folder",
            CheckStatus::ActionNeeded,
            "The service's job folder could not be inspected.",
        )
        .detail(path),
    }
}

fn validate_ports(config: &InspectionConfig) -> Result<(), String> {
    if config.external_port == 0 {
        return Err("the external service port must be nonzero".into());
    }
    if config.external_port == config.editor_port {
        return Err(format!(
            "port {} is the editor's private MCP, not the external service",
            config.editor_port
        ));
    }
    Ok(())
}

fn service_offline_check(paths: &SetupPaths, config: &InspectionConfig) -> Check {
    if let Err(error) = validate_ports(config) {
        return Check::new(
            CheckId::ExternalService,
            "Headless MCP service",
            CheckStatus::Insecure,
            error,
        )
        .hint("Use a separate nonzero external port (7332 by default).");
    }
    Check::new(
        CheckId::ExternalService,
        "Headless MCP service",
        CheckStatus::Unknown,
        "The external service was not contacted (live check is off).",
    )
    .detail(paths.external_url(config.external_port))
    .hint("Run the opt-in live check, or start the service with the previewed command. A bare port check alone would not prove a connection.")
}

fn probe_service(
    paths: &SetupPaths,
    config: &InspectionConfig,
    token: &TokenFacts,
    endpoint: Option<&dyn EndpointProbe>,
    authenticate: bool,
) -> (Check, Option<ServiceReachability>) {
    if let Err(error) = validate_ports(config) {
        return (
            Check::new(
                CheckId::ExternalService,
                "Headless MCP service",
                CheckStatus::Insecure,
                error,
            )
            .hint("Use a separate nonzero external port (7332 by default)."),
            None,
        );
    }
    let Some(endpoint) = endpoint else {
        return (service_offline_check(paths, config), None);
    };
    // Ordinary checks never read or send the token. Only the separate,
    // consented authenticated check does, and only when the token is safe.
    let credential = if authenticate {
        if token.state != TokenState::Valid {
            return (
                Check::new(
                    CheckId::ExternalService,
                    "Headless MCP service",
                    CheckStatus::ActionNeeded,
                    "An authenticated check needs a valid token; none was sent.",
                )
                .detail(paths.token_path.display().to_string())
                .hint("Create or review the token first, then retry the separately approved authenticated check."),
                None,
            );
        }
        match read_token_value(&paths.token_path) {
            Some(value) => Some(value),
            None => {
                return (
                    Check::new(
                        CheckId::ExternalService,
                        "Headless MCP service",
                        CheckStatus::ActionNeeded,
                        "The token could not be read; no probe was sent.",
                    )
                    .detail(paths.token_path.display().to_string())
                    .hint("Check the token file's permissions and retry."),
                    None,
                );
            }
        }
    } else {
        None
    };
    let mut result = endpoint.probe(
        LOOPBACK,
        config.external_port,
        credential.as_deref(),
        PROBE_TIMEOUT,
    );
    if credential.is_none()
        && let ServiceReachability::Authenticated { .. } = result
    {
        result = ServiceReachability::PortOccupiedUnverified {
            reason:
                "the MCP initialize succeeded without a token; the documented service requires one"
                    .into(),
        };
    }
    let check = service_probe_check(paths, config, &result);
    (check, Some(result))
}

fn service_probe_check(
    paths: &SetupPaths,
    config: &InspectionConfig,
    result: &ServiceReachability,
) -> Check {
    let url = paths.external_url(config.external_port);
    match result {
        ServiceReachability::Authenticated { server_name } => Check::new(
            CheckId::ExternalService,
            "Headless MCP service",
            CheckStatus::Ready,
            format!(
                "OpenDraw answered an authenticated MCP initialize as {server_name}."
            ),
        )
        .detail(url)
        .hint("The token was accepted. Start a new chat so OpenCode picks up the tool list."),
        ServiceReachability::AuthenticationUnverified { reason } => Check::new(
            CheckId::ExternalService,
            "Headless MCP service",
            CheckStatus::Unknown,
            "The listener requires a token; authentication and identity are unverified (no token was sent).",
        )
        .detail(format!("{url}: {reason}"))
        .hint("Do not say connected. A listener can receive the token only through the separate, explicitly approved authenticated check."),
        ServiceReachability::TokenRejected => Check::new(
            CheckId::ExternalService,
            "Headless MCP service",
            CheckStatus::ActionNeeded,
            "The listener rejected the token; identity is unverified.",
        )
        .detail(url)
        .hint("The running service may use a different token file. Restart it with the previewed token, or recreate the token consistently."),
        ServiceReachability::NotListening => Check::new(
            CheckId::ExternalService,
            "Headless MCP service",
            CheckStatus::ActionNeeded,
            "Nothing is listening on the external service port.",
        )
        .detail(url)
        .hint("Start the service with the previewed command, or check your service manager."),
        ServiceReachability::PortOccupiedUnverified { reason } => Check::new(
            CheckId::ExternalService,
            "Headless MCP service",
            CheckStatus::Unknown,
            "The listener is unverified as the authenticated OpenDraw service.",
        )
        .detail(format!("{url}: {reason}"))
        .hint("Do not say connected. Stop the other program or choose another port; a TCP connect alone is not proof."),
        ServiceReachability::Failed { reason } => Check::new(
            CheckId::ExternalService,
            "Headless MCP service",
            CheckStatus::Unknown,
            "The MCP check did not complete (unverified).",
        )
        .detail(reason)
        .hint("Retry the live check; the service may still be starting."),
    }
}

fn editor_check(config: &InspectionConfig) -> Check {
    Check::new(
        CheckId::EditorService,
        "Editor private MCP",
        CheckStatus::NotApplicable,
        format!(
            "The editor's private MCP stays on 127.0.0.1:{} and is separate.",
            config.editor_port
        ),
    )
    .detail("Chats must connect to the external service, never to the editor's port.")
}

fn live_window_check() -> Check {
    Check::new(
        CheckId::LiveWindowAccess,
        "Live window access",
        CheckStatus::NotApplicable,
        "Off by default; setup does not change it.",
    )
    .detail(
        "Turning on Let OpenCode chats draw in this window remains a separate, explicit setting.",
    )
}

// ---------------------------------------------------------------------------
// Fragment and manual steps
// ---------------------------------------------------------------------------

/// Builds the OpenCode V2 MCP fragment. It contains a token-file reference, not
/// a token value.
pub fn mcp_fragment(
    paths: &SetupPaths,
    external_port: u16,
    editor_port: u16,
) -> Result<String, String> {
    if external_port == 0 {
        return Err("the external service port must be nonzero".into());
    }
    if external_port == editor_port {
        return Err(format!(
            "port {external_port} is the editor's private MCP, not the external service"
        ));
    }
    let value = json!({
        "$schema": "https://opencode.ai/config.json",
        "mcp": { "servers": { SERVER_NAME: {
            "type": "remote",
            "url": paths.external_url(external_port),
            "oauth": false,
            "codemode": false,
            "protocol": "legacy",
            "headers": { "Authorization": paths.token_reference() }
        } } }
    });
    serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
}

fn preview_for(
    paths: &SetupPaths,
    config: &ConfigInspection,
    token: &TokenFacts,
    env: &Environment,
    options: &InspectionConfig,
) -> Result<SetupPreview, String> {
    let fragment = mcp_fragment(paths, options.external_port, options.editor_port)?;
    let mut steps = Vec::new();
    let token_dir = paths
        .token_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let token_dir_facts = inspect_directory(&token_dir, false);
    let token_dir_insecure = matches!(
        token_dir_facts.state,
        DirState::Insecure | DirState::NotDirectory
    );

    match token.state {
        TokenState::Valid => steps.push(SetupStep {
            title: "Keep the existing service token".into(),
            body: format!(
                "A valid owner-only token already exists at {}. Do not paste it into the configuration or a chat.",
                token.path.display()
            ),
            command: None,
            required: false,
        }),
        TokenState::Missing => {
            steps.push(SetupStep {
                title: "Create a private service token".into(),
                body: format!(
                    "Create {} with a random secret that only you can read. set -C refuses to replace an existing file.",
                    token.path.display()
                ),
                command: Some(format!(
                    "mkdir -p {dir} && chmod 700 {dir}\n(umask 077; set -C; openssl rand -hex 32 > {file})",
                    dir = shell_quote_path(&token_dir),
                    file = shell_quote_path(&token.path)
                )),
                required: true,
            });
        }
        TokenState::Insecure if token.issue == Some(TokenIssue::Permissions) => {
            steps.push(SetupStep {
                title: "Fix the service token permissions".into(),
                body: format!(
                    "{} exists but is readable by others. Keep the token and restrict the file; do not replace it.",
                    token.path.display()
                ),
                command: Some(format!("chmod 600 {}", shell_quote_path(&token.path))),
                required: true,
            });
        }
        TokenState::Insecure | TokenState::Unreadable => {
            steps.push(SetupStep {
                title: "Repair the service token".into(),
                body: format!(
                    "{} is not safe to use: {}. OpenDraw will not overwrite it. After you decide what to do with the existing path, move it aside yourself and create a new token with the documented command.",
                    token.path.display(),
                    token.reason.as_deref().unwrap_or("unknown problem")
                ),
                command: None,
                required: true,
            });
        }
    }

    if token_dir_insecure && token.state == TokenState::Valid {
        steps.push(SetupStep {
            title: "Make the token folder safe".into(),
            body: format!(
                "{} is group- or world-writable. Remove those write bits without moving the token.",
                token_dir.display()
            ),
            command: Some(format!("chmod go-w {}", shell_quote_path(&token_dir))),
            required: true,
        });
    }

    steps.push(SetupStep {
        title: "Start the headless service".into(),
        body: "Run this in the foreground, or add the same command to your own service manager. It binds 127.0.0.1 only and requires the token on every route.".into(),
        command: Some(format!(
            "{} --serve --port {} --token-file {} --data-dir {}",
            shell_quote_path(&paths.executable),
            options.external_port,
            shell_quote_path(&paths.token_path),
            shell_quote_path(&paths.data_dir)
        )),
        required: true,
    });

    let config_body = if !config.exists {
        format!(
            "Create {} with exactly the previewed fragment. OpenDraw does not write that file for you.",
            config.chosen.display()
        )
    } else if config.empty {
        format!(
            "{} is empty. Use the previewed fragment as its content, or merge it by hand.",
            config.chosen.display()
        )
    } else if config.has_comments {
        format!(
            "Merge only mcp.servers.{SERVER_NAME} into {}. Keep every comment and every other setting; OpenDraw does not rewrite this file.",
            config.chosen.display()
        )
    } else {
        format!(
            "Merge only mcp.servers.{SERVER_NAME} into {}. Keep every other setting; OpenDraw does not edit this file automatically.",
            config.chosen.display()
        )
    };
    steps.push(SetupStep {
        title: "Add the MCP server to OpenCode".into(),
        body: config_body,
        command: None,
        required: true,
    });
    steps.push(SetupStep {
        title: "Verify the connection".into(),
        body: "List the MCP servers OpenCode knows. The new server should appear without an authentication error.".into(),
        command: Some("opencode mcp list".into()),
        required: true,
    });
    steps.push(SetupStep {
        title: "Reconnect open chats".into(),
        body: "Chats that were already open keep their old tool list. Start a new chat, or restart OpenCode, after the service starts or a new build is installed.".into(),
        command: None,
        required: false,
    });

    let mut notes = vec![
        format!(
            "The editor's private MCP stays on 127.0.0.1:{}. Chats connect to the separate external service on 127.0.0.1:{}.",
            options.editor_port, options.external_port
        ),
        "Live window access (Let OpenCode chats draw in this window) remains off by default; this setup does not change it.".into(),
        "The token is read through OpenCode's {file:...} reference. Never paste its value into the configuration, a chat or a log.".into(),
        "Do not use a bare opencode mcp add --url command: the CLI flags do not set oauth, codemode or protocol. Merge the previewed fragment instead.".into(),
        "These checks call no model and use no credits.".into(),
    ];
    if config.has_comments {
        notes.push(
            "The existing configuration uses JSONC comments. Merge the fragment by hand so they survive."
                .into(),
        );
    }
    if config
        .candidates
        .iter()
        .filter(|c| c.kind != ConfigFileKind::Missing)
        .count()
        > 1
    {
        notes.push(
            "More than one OpenCode configuration file exists. Confirm which one OpenCode loads before merging."
                .into(),
        );
    }
    if config.source == ConfigSource::EnvironmentOverride {
        notes.push(
            "OPENCODE_CONFIG is set, so OpenCode uses that file instead of the default configuration folder."
                .into(),
        );
    }
    if config.is_symlink {
        notes.push(
            "The configuration path is a symbolic link; merging changes its target file.".into(),
        );
    }
    if find_program(env.path.as_deref(), "opencode").is_none() && options.opencode_program.is_none()
    {
        notes.push(
            "The OpenCode CLI was not found on PATH; install it before the verification step."
                .into(),
        );
    }

    Ok(SetupPreview {
        server_name: SERVER_NAME.into(),
        external_port: options.external_port,
        editor_port: options.editor_port,
        url: paths.external_url(options.external_port),
        fragment,
        config_path: config.chosen.clone(),
        config_source: config.source,
        config_exists: config.exists,
        config_has_comments: config.has_comments,
        manual_merge_required: config.exists,
        fragment_is_complete_file: !config.exists || config.empty,
        token_path: paths.token_path.clone(),
        steps,
        notes,
    })
}

/// One call for a UI that only needs the preview: inspect, then return it.
pub fn setup_preview(env: &Environment, config: &InspectionConfig) -> Result<SetupPreview, String> {
    let report = inspect(env, config);
    report.preview.ok_or_else(|| {
        report
            .preview_error
            .or(report.path_error)
            .unwrap_or_else(|| "setup preview is unavailable".into())
    })
}

fn shell_quote_path(path: &Path) -> String {
    shell_quote(&path.to_string_lossy())
}

/// Quotes one shell word conservatively. Safe characters stay bare; everything
/// else is single-quoted, with embedded single quotes escaped.
pub fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-./:@%+=,~".contains(&b))
    {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------------------
// Finding the CLI
// ---------------------------------------------------------------------------

/// The extensions Windows treats as programs when a name is looked up without one. Windows
/// uses the PATHEXT variable for this; the default is the list Windows ships with.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// What the file system says about one candidate path: whether it is a regular file and, on Unix, its mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFacts {
    /// True for a regular file; directories and other entries are never programs.
    pub is_file: bool,
    /// The Unix permission bits, or None where the platform has none (Windows).
    pub unix_mode: Option<u32>,
}

/// Splits a PATHEXT value such as `.COM;.EXE` into lower-case extensions with their dot. An unset or empty
/// value falls back to the Windows default, so a lookup always has extensions to try.
pub fn parse_pathext(value: Option<&OsStr>) -> Vec<String> {
    let text = value
        .map(|v| v.to_string_lossy().into_owned())
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_PATHEXT.to_owned());
    text.split(';')
        .map(|ext| ext.trim().to_ascii_lowercase())
        .filter(|ext| ext.len() > 1 && ext.starts_with('.'))
        .collect()
}

/// Whether a file is a program the operating system will run. On Windows the file name must end in one of
/// the PATHEXT extensions, whatever its mode; elsewhere the file needs an execute bit.
pub fn is_program_file(
    facts: FileFacts,
    file_name: &OsStr,
    pathext: &[String],
    windows: bool,
) -> bool {
    if !facts.is_file {
        return false;
    }
    if windows {
        let name = file_name.to_string_lossy().to_ascii_lowercase();
        return pathext.iter().any(|ext| name.ends_with(ext.as_str()));
    }
    facts.unix_mode.is_some_and(|mode| mode & 0o111 != 0)
}

/// The file names to try for `program` inside one directory, in order. On Windows the name as typed comes
/// first, then the name with each PATHEXT extension appended (so `opencode` finds `opencode.cmd`).
pub fn candidate_names(program: &str, pathext: &[String], windows: bool) -> Vec<String> {
    let mut names = vec![program.to_owned()];
    if windows {
        names.extend(pathext.iter().map(|ext| format!("{program}{ext}")));
    }
    names
}

/// Finds a program in the directories of `path` without running it. The file facts come from `facts`, so
/// the lookup can be tested with made-up files on any platform.
pub fn find_program_with(
    path: Option<&OsStr>,
    program: &str,
    pathext: Option<&OsStr>,
    windows: bool,
    facts: impl Fn(&Path) -> Option<FileFacts>,
) -> Option<PathBuf> {
    let path = path?;
    let pathext = parse_pathext(pathext);
    for directory in std::env::split_paths(path) {
        if directory.as_os_str().is_empty() {
            continue;
        }
        for name in candidate_names(program, &pathext, windows) {
            let candidate = directory.join(&name);
            if let Some(found) = facts(&candidate)
                && is_program_file(found, OsStr::new(&name), &pathext, windows)
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// Whether a path is a program the operating system will run, checked on this file system.
fn is_executable_file(path: &Path) -> bool {
    let Some(facts) = file_facts(path) else {
        return false;
    };
    let name = path.file_name().unwrap_or_default();
    let pathext = parse_pathext(std::env::var_os("PATHEXT").as_deref());
    is_program_file(facts, name, &pathext, cfg!(windows))
}

/// The facts of a path on this file system, or None when it does not exist or cannot be read.
fn file_facts(path: &Path) -> Option<FileFacts> {
    let meta = fs::metadata(path).ok()?;
    Some(FileFacts {
        is_file: meta.is_file(),
        unix_mode: mode_of(&meta),
    })
}

/// Finds a program on PATH without running it. Directories and non-executable
/// files are skipped. On Windows PATHEXT decides which file names are programs.
pub fn find_program(path: Option<&OsStr>, program: &str) -> Option<PathBuf> {
    find_program_with(
        path,
        program,
        std::env::var_os("PATHEXT").as_deref(),
        cfg!(windows),
        file_facts,
    )
}

// ---------------------------------------------------------------------------
// Token creation (explicit consent, no clobber)
// ---------------------------------------------------------------------------

/// Construct this only after the person has explicitly approved creating a
/// token. It is not proof, but it keeps the consent gate in the API surface and
/// makes an accidental call visible in review.
#[derive(Clone, Copy, Debug)]
pub struct UserConsent(());

impl UserConsent {
    pub fn after_explicit_approval() -> Self {
        Self(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenOutcome {
    pub path: PathBuf,
    /// False when a safe existing token was left untouched.
    pub created: bool,
    pub characters: usize,
    pub mode: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenError {
    Io(String),
    ParentInsecure(String),
    Symlink(PathBuf),
    NotRegularFile(PathBuf),
    Permissions(PathBuf),
    InvalidContent(PathBuf),
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot create the token: {error}"),
            Self::ParentInsecure(error) => write!(f, "unsafe token folder: {error}"),
            Self::Symlink(path) => write!(
                f,
                "{} is a symbolic link; the token must be a regular file",
                path.display()
            ),
            Self::NotRegularFile(path) => {
                write!(f, "{} is not a regular file", path.display())
            }
            Self::Permissions(path) => write!(
                f,
                "{} is readable by group or others; fix it with chmod 600 instead of overwriting it",
                path.display()
            ),
            Self::InvalidContent(path) => write!(
                f,
                "{} does not contain a valid 32-512 character token; move it aside yourself instead of overwriting it",
                path.display()
            ),
        }
    }
}

impl std::error::Error for TokenError {}

/// Creates the service token at paths.token_path if it does not exist.
///
/// - requires explicit consent through UserConsent;
/// - creates the token folder with mode 0700 if missing, and refuses an unsafe
///   existing folder;
/// - refuses symlinks, non-files, group/other-readable files and invalid
///   existing content, and leaves them untouched;
/// - creates with create_new (no clobber) and mode 0600;
/// - uses a random 64-character hex secret;
/// - returns metadata only, never the token.
pub fn create_token(paths: &SetupPaths, _consent: UserConsent) -> Result<TokenOutcome, TokenError> {
    crate::migrate::write_allowed().map_err(TokenError::Io)?;
    let parent = paths
        .token_path
        .parent()
        .ok_or_else(|| TokenError::Io("the token path has no parent folder".into()))?;
    ensure_private_directory(parent)?;

    match regular_token_file(&paths.token_path) {
        Ok(Some(characters)) => {
            return Ok(TokenOutcome {
                path: paths.token_path.clone(),
                created: false,
                characters,
                mode: file_kind(&paths.token_path).1.as_ref().and_then(mode_of),
            });
        }
        Ok(None) => {}
        Err(error) => return Err(error),
    }

    let token = random_token();
    let characters = token.len();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = match options.open(&paths.token_path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return match regular_token_file(&paths.token_path) {
                Ok(Some(characters)) => Ok(TokenOutcome {
                    path: paths.token_path.clone(),
                    created: false,
                    characters,
                    mode: file_kind(&paths.token_path).1.as_ref().and_then(mode_of),
                }),
                Ok(None) => Err(TokenError::Io(
                    "the token appeared and then vanished".into(),
                )),
                Err(error) => Err(error),
            };
        }
        Err(error) => return Err(TokenError::Io(format!("cannot create the token: {error}"))),
    };
    #[cfg(unix)]
    if let Err(error) = {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&paths.token_path, fs::Permissions::from_mode(0o600))
    } {
        let _ = fs::remove_file(&paths.token_path);
        return Err(TokenError::Io(format!(
            "cannot make the token owner-only: {error}"
        )));
    }
    if let Err(error) = file
        .write_all(format!("{token}\n").as_bytes())
        .and_then(|()| file.sync_all())
    {
        let _ = fs::remove_file(&paths.token_path);
        return Err(TokenError::Io(format!("cannot write the token: {error}")));
    }
    drop(file);
    let mode = file_kind(&paths.token_path).1.as_ref().and_then(mode_of);
    Ok(TokenOutcome {
        path: paths.token_path.clone(),
        created: true,
        characters,
        mode,
    })
}

fn regular_token_file(path: &Path) -> Result<Option<usize>, TokenError> {
    let (kind, meta) = file_kind(path);
    let Some(meta) = meta else {
        return match kind {
            ConfigFileKind::Missing => Ok(None),
            _ => Err(TokenError::Io("the token file cannot be inspected".into())),
        };
    };
    match kind {
        ConfigFileKind::Missing => Ok(None),
        ConfigFileKind::Unreadable => {
            Err(TokenError::Io("the token file cannot be inspected".into()))
        }
        ConfigFileKind::Symlink => Err(TokenError::Symlink(path.to_path_buf())),
        ConfigFileKind::Other => Err(TokenError::NotRegularFile(path.to_path_buf())),
        ConfigFileKind::Regular => {
            if !mode_is_private(mode_of(&meta), 0o077) {
                return Err(TokenError::Permissions(path.to_path_buf()));
            }
            let characters = read_token_characters(path)
                .map_err(|_| TokenError::InvalidContent(path.to_path_buf()))?;
            Ok(Some(characters))
        }
    }
}

fn ensure_private_directory(path: &Path) -> Result<(), TokenError> {
    match fs::symlink_metadata(path) {
        Ok(_) => {
            let facts = inspect_directory(path, false);
            if facts.state != DirState::Private {
                return Err(TokenError::ParentInsecure(format!(
                    "{}: {}",
                    path.display(),
                    facts
                        .reason
                        .unwrap_or_else(|| "not a private directory".into())
                )));
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|error| {
                TokenError::Io(format!("cannot create {}: {error}", path.display()))
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|error| {
                    TokenError::Io(format!("cannot make {} private: {error}", path.display()))
                })?;
            }
            Ok(())
        }
        Err(error) => Err(TokenError::Io(format!(
            "cannot inspect {}: {error}",
            path.display()
        ))),
    }
}

fn random_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

// ---------------------------------------------------------------------------
// Starting the external service (explicit consent, no clobber, loopback only)
// ---------------------------------------------------------------------------

/// Construct this only after the person has explicitly approved starting the
/// local headless service. Starting is never automatic and never at login.
#[derive(Clone, Copy, Debug)]
pub struct StartConsent(());

impl StartConsent {
    pub fn after_explicit_approval() -> Self {
        Self(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceStartOptions {
    pub port: u16,
    /// The editor's private MCP port, refused as an external service port.
    pub editor_port: u16,
    /// How long to watch a freshly spawned process before reporting success.
    pub startup_grace: Duration,
}

impl Default for ServiceStartOptions {
    fn default() -> Self {
        Self {
            port: DEFAULT_EXTERNAL_PORT,
            editor_port: DEFAULT_EDITOR_PORT,
            startup_grace: Duration::from_millis(350),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    InvalidPort(String),
    TokenMissing(PathBuf),
    TokenUnsafe(String),
    DataDirUnsafe(String),
    ProgramMissing(PathBuf),
    PortInUse(u16),
    Spawn(String),
    Exited { code: Option<i32> },
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPort(error) => write!(f, "invalid service port: {error}"),
            Self::TokenMissing(path) => write!(
                f,
                "the service token does not exist at {}; create or review it first",
                path.display()
            ),
            Self::TokenUnsafe(error) => write!(f, "the service token is not safe to use: {error}"),
            Self::DataDirUnsafe(error) => {
                write!(f, "the service's data folder is not safe to use: {error}")
            }
            Self::ProgramMissing(path) => {
                write!(f, "{} is not an executable OpenDraw binary", path.display())
            }
            Self::PortInUse(port) => write!(
                f,
                "127.0.0.1:{port} is already in use; stop that program or choose another port"
            ),
            Self::Spawn(error) => write!(f, "cannot start the service: {error}"),
            Self::Exited { code } => match code {
                Some(code) => write!(f, "the service exited immediately with status {code}"),
                None => write!(f, "the service exited immediately"),
            },
        }
    }
}

impl std::error::Error for StartError {}

/// A service process started by start_service. Dropping this value does not
/// stop the process; call stop when the person wants it stopped. Use pid, url
/// and is_running for the UI.
#[derive(Debug)]
pub struct RunningService {
    child: std::process::Child,
    port: u16,
    url: String,
}

impl RunningService {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Sends SIGTERM on Unix (or kills on other platforms), waits up to the
    /// timeout, then kills if it is still running. Idempotent.
    pub fn stop(&mut self, timeout: Duration) -> Result<(), String> {
        if !self.is_running() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            let pid = self.child.id();
            if pid <= i32::MAX as u32 {
                // SIGTERM lets the service close its listener and jobs cleanly.
                let result = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
                if result != 0 && self.is_running() {
                    // Fall through to the kill path; do not treat a vanished
                    // process as an error.
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.kill();
        }
        if self.wait_for_exit(timeout) {
            return Ok(());
        }
        self.child
            .kill()
            .map_err(|error| format!("cannot stop the service: {error}"))?;
        self.child
            .wait()
            .map_err(|error| format!("cannot reap the service: {error}"))?;
        Ok(())
    }

    fn wait_for_exit(&mut self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return true,
                Ok(None) => {}
                Err(_) => return false,
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for RunningService {
    fn drop(&mut self) {
        // Reap an exited child; do not stop a service the person may still use.
        let _ = self.child.try_wait();
    }
}

/// Starts the local headless service as a child of the caller.
///
/// Requirements, all checked before spawning:
/// - explicit consent through StartConsent;
/// - a valid, owner-only token file already exists (create_token creates or
///   reuses one; this function never writes or replaces it);
/// - the data folder is missing (the service creates it) or private (0700);
/// - the executable is a real executable file;
/// - the chosen port is nonzero, different from the editor's private port, and
///   currently free on 127.0.0.1.
///
/// The service binds loopback only. No OpenCode configuration is touched, no
/// token value is logged or returned, and nothing is registered at login. The
/// call blocks for at most startup_grace while checking that the process did
/// not exit immediately; run it off the UI thread.
pub fn start_service(
    paths: &SetupPaths,
    options: &ServiceStartOptions,
    _consent: StartConsent,
) -> Result<RunningService, StartError> {
    if options.port == 0 || options.port == options.editor_port {
        return Err(StartError::InvalidPort(format!(
            "use a nonzero external port different from the editor's private port {}",
            options.editor_port
        )));
    }
    match regular_token_file(&paths.token_path) {
        Ok(Some(_)) => {}
        Ok(None) => return Err(StartError::TokenMissing(paths.token_path.clone())),
        Err(error) => return Err(StartError::TokenUnsafe(error.to_string())),
    }
    match inspect_directory(&paths.data_dir, true).state {
        DirState::Missing | DirState::Private => {}
        DirState::Insecure | DirState::NotDirectory => {
            return Err(StartError::DataDirUnsafe(
                "the folder must be a private directory (mode 0700)".into(),
            ));
        }
        DirState::Unreadable => {
            return Err(StartError::DataDirUnsafe(
                "the folder could not be inspected".into(),
            ));
        }
    }
    if !is_executable_file(&paths.executable) {
        return Err(StartError::ProgramMissing(paths.executable.clone()));
    }
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], options.port));
    match std::net::TcpListener::bind(address) {
        Ok(listener) => drop(listener),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            return Err(StartError::PortInUse(options.port));
        }
        Err(error) => {
            return Err(StartError::InvalidPort(format!(
                "cannot bind 127.0.0.1:{}: {error}",
                options.port
            )));
        }
    }
    let mut child = std::process::Command::new(&paths.executable)
        .arg("--serve")
        .arg("--port")
        .arg(options.port.to_string())
        .arg("--token-file")
        .arg(&paths.token_path)
        .arg("--data-dir")
        .arg(&paths.data_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| StartError::Spawn(error.to_string()))?;
    let deadline = std::time::Instant::now() + options.startup_grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(StartError::Exited {
                    code: status.code(),
                });
            }
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StartError::Spawn(error.to_string()));
            }
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(RunningService {
        child,
        port: options.port,
        url: paths.external_url(options.port),
    })
}

fn one_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    line.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Scratch {
        root: PathBuf,
    }

    impl Scratch {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "opendraw-setup-{}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
                label
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn env(&self) -> Environment {
            Environment {
                config_home: Some(self.root.join("config")),
                data_home: Some(self.root.join("data")),
                home: Some(self.root.join("home")),
                opendraw_home: None,
                appdata: None,
                localappdata: None,
                opencode_config: None,
                path: Some(OsString::new()),
                executable: Some(self.root.join("bin/opendraw")),
            }
        }

        fn paths(&self) -> SetupPaths {
            SetupPaths::resolve(&self.env()).unwrap()
        }

        fn config_dir(&self) -> PathBuf {
            self.root.join("config/opendraw")
        }

        fn token_path(&self) -> PathBuf {
            self.config_dir().join(TOKEN_FILE_NAME)
        }

        fn opencode_dir(&self) -> PathBuf {
            self.root.join("config/opencode")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn write_mode(path: &Path, text: &str, mode: u32) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        {
            let _ = mode;
        }
    }

    fn write_private(path: &Path, text: &str) {
        write_mode(path, text, 0o600);
    }

    fn secret() -> String {
        "ab".repeat(32)
    }

    fn put_token(scratch: &Scratch) -> String {
        let secret = secret();
        let dir = scratch.config_dir();
        fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        write_private(&scratch.token_path(), &format!("{secret}\n"));
        secret
    }

    fn fake_cli(scratch: &Scratch) -> PathBuf {
        let path = scratch.root.join("bin/opencode");
        write_mode(&path, "", 0o755);
        path
    }

    fn inspection(scratch: &Scratch, live: LiveMode) -> Report {
        inspect(
            &scratch.env(),
            &InspectionConfig {
                live,
                ..Default::default()
            },
        )
    }

    fn check(report: &Report, id: CheckId) -> &Check {
        report
            .checks
            .iter()
            .find(|check| check.id == id)
            .unwrap_or_else(|| panic!("missing check {id:?}"))
    }

    #[test]
    fn opendraw_home_moves_the_setup_folders_like_the_app() {
        let env = Environment {
            opendraw_home: Some(PathBuf::from("/scratch/od")),
            config_home: Some(PathBuf::from("/xdg/config")),
            home: Some(PathBuf::from("/home/me")),
            ..Default::default()
        };
        let paths = SetupPaths::resolve_for(&env, Platform::Linux).unwrap();
        assert_eq!(
            paths.token_path,
            PathBuf::from("/scratch/od/config/service-token")
        );
        assert_eq!(paths.data_dir, PathBuf::from("/scratch/od/data/jobs"));
        assert_eq!(
            paths.opencode_config_dir,
            PathBuf::from("/scratch/od/integration/opencode")
        );
        assert_eq!(
            paths.opencode_config_candidates,
            vec![
                PathBuf::from("/scratch/od/integration/opencode/opencode.jsonc"),
                PathBuf::from("/scratch/od/integration/opencode/opencode.json")
            ]
        );
    }

    #[test]
    fn windows_paths_follow_appdata_and_localappdata() {
        let appdata = PathBuf::from(r"C:\Users\u\AppData\Roaming");
        let local = PathBuf::from(r"C:\Users\u\AppData\Local");
        let env = Environment {
            home: Some(PathBuf::from(r"C:\Users\u")),
            appdata: Some(appdata.clone()),
            localappdata: Some(local.clone()),
            ..Default::default()
        };
        let paths = SetupPaths::resolve_for(&env, Platform::Windows).unwrap();
        assert_eq!(
            paths.token_path,
            appdata
                .join("OpenDraw")
                .join("config")
                .join(TOKEN_FILE_NAME)
        );
        assert_eq!(
            paths.data_dir,
            local.join("OpenDraw").join("data").join("jobs")
        );
        assert_eq!(
            paths.opencode_config_dir,
            PathBuf::from(r"C:\Users\u")
                .join(".config")
                .join("opencode")
        );
    }

    #[test]
    fn paths_prefer_absolute_xdg_and_fall_back_to_home() {
        let env = Environment {
            config_home: Some(PathBuf::from("/xdg/config")),
            data_home: Some(PathBuf::from("/xdg/data")),
            home: Some(PathBuf::from("/home/me")),
            ..Default::default()
        };
        let paths = SetupPaths::resolve(&env).unwrap();
        assert_eq!(
            paths.token_path,
            PathBuf::from("/xdg/config/opendraw/service-token")
        );
        assert_eq!(paths.data_dir, PathBuf::from("/xdg/data/opendraw/jobs"));
        assert_eq!(
            paths.opencode_config_candidates,
            vec![
                PathBuf::from("/xdg/config/opencode/opencode.jsonc"),
                PathBuf::from("/xdg/config/opencode/opencode.json")
            ]
        );

        let env = Environment {
            home: Some(PathBuf::from("/home/me")),
            ..Default::default()
        };
        let paths = SetupPaths::resolve(&env).unwrap();
        assert_eq!(
            paths.token_path,
            PathBuf::from("/home/me/.config/opendraw/service-token")
        );
        assert_eq!(
            paths.data_dir,
            PathBuf::from("/home/me/.local/share/opendraw/jobs")
        );

        let env = Environment {
            config_home: Some(PathBuf::from("relative")),
            data_home: Some(PathBuf::from("relative")),
            home: Some(PathBuf::from("/home/me")),
            ..Default::default()
        };
        let paths = SetupPaths::resolve(&env).unwrap();
        assert_eq!(
            paths.token_path,
            PathBuf::from("/home/me/.config/opendraw/service-token")
        );
    }

    #[test]
    fn paths_report_missing_home_and_relative_opencode_override() {
        let report = inspect(&Environment::default(), &InspectionConfig::default());
        assert!(report.paths.is_none());
        let error = report.path_error.clone().unwrap();
        assert!(error.contains("HOME"), "{error}");
        assert!(report.preview.is_none());
        assert_eq!(report.overall(), CheckStatus::ActionNeeded);

        let env = Environment {
            home: Some(PathBuf::from("/home/me")),
            opencode_config: Some(PathBuf::from("relative.jsonc")),
            ..Default::default()
        };
        let error = SetupPaths::resolve(&env).unwrap_err();
        assert!(error.contains("absolute"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn find_program_skips_directories_and_non_executables() {
        use std::os::unix::fs::PermissionsExt;

        let scratch = Scratch::new("path");
        let bin = scratch.root.join("bin");
        fs::create_dir_all(bin.join("opencode")).unwrap();
        let path = OsString::from(bin.as_os_str());
        assert!(find_program(Some(&path), "opencode").is_none());

        fs::remove_dir(bin.join("opencode")).unwrap();
        fs::write(bin.join("opencode"), "x").unwrap();
        fs::set_permissions(bin.join("opencode"), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(find_program(Some(&path), "opencode").is_none());

        fs::set_permissions(bin.join("opencode"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            find_program(Some(&path), "opencode"),
            Some(bin.join("opencode"))
        );
    }

    struct CountCommand {
        calls: AtomicUsize,
        result: Result<CommandOutput, String>,
    }

    impl CountCommand {
        fn new(result: Result<CommandOutput, String>) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                result,
            }
        }
    }

    impl CommandRunner for CountCommand {
        fn run(
            &self,
            _program: &Path,
            _args: &[&str],
            _timeout: Duration,
        ) -> Result<CommandOutput, String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.result.clone()
        }
    }

    struct CountEndpoint {
        calls: AtomicUsize,
        state: ServiceReachability,
        seen_token: Mutex<Option<String>>,
    }

    impl CountEndpoint {
        fn new(state: ServiceReachability) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                state,
                seen_token: Mutex::new(None),
            }
        }
    }

    impl EndpointProbe for CountEndpoint {
        fn probe(
            &self,
            _host: &str,
            _port: u16,
            token: Option<&str>,
            _timeout: Duration,
        ) -> ServiceReachability {
            self.calls.fetch_add(1, Ordering::Relaxed);
            *self.seen_token.lock().unwrap() = token.map(str::to_owned);
            self.state.clone()
        }
    }

    #[test]
    fn default_inspection_is_read_only_and_never_probes() {
        let scratch = Scratch::new("default");
        let env = scratch.env();
        let command = CountCommand::new(Ok(CommandOutput {
            success: true,
            stdout: "1.0\n".into(),
            stderr: String::new(),
        }));
        let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
            server_name: SERVER_NAME.into(),
        });
        let report = inspect_with(
            &env,
            &InspectionConfig::default(),
            Some(&command),
            Some(&endpoint),
        );
        assert_eq!(command.calls.load(Ordering::Relaxed), 0);
        assert_eq!(endpoint.calls.load(Ordering::Relaxed), 0);
        assert!(!report.probe_authenticated);
        assert_eq!(report.token.as_ref().unwrap().state, TokenState::Missing);
        assert_eq!(
            check(&report, CheckId::ServiceToken).status,
            CheckStatus::ActionNeeded
        );
        assert_eq!(
            check(&report, CheckId::OpenCodeConfig).status,
            CheckStatus::ActionNeeded
        );
        assert_eq!(
            check(&report, CheckId::ExternalService).status,
            CheckStatus::Unknown
        );
        let preview = report
            .preview
            .as_ref()
            .expect("a preview is always available");
        assert_eq!(preview.external_port, DEFAULT_EXTERNAL_PORT);
        assert_eq!(preview.editor_port, DEFAULT_EDITOR_PORT);
        assert!(
            preview
                .steps
                .iter()
                .any(|step| step.title.contains("Create a private"))
        );
        assert!(preview.steps.iter().any(|step| {
            step.command
                .as_deref()
                .is_some_and(|c| c.contains("--serve"))
        }));
        assert_eq!(report.overall(), CheckStatus::ActionNeeded);
    }

    #[test]
    fn a_valid_token_is_ready_and_its_secret_never_appears() {
        let scratch = Scratch::new("valid-token");
        let secret = put_token(&scratch);
        let report = inspection(&scratch, LiveMode::None);
        let token = report.token.as_ref().unwrap();
        assert_eq!(token.state, TokenState::Valid);
        assert_eq!(token.characters, Some(64));
        assert_eq!(token.mode, Some(0o600));
        assert_eq!(
            check(&report, CheckId::ServiceToken).status,
            CheckStatus::Ready
        );
        assert_eq!(
            check(&report, CheckId::TokenFolder).status,
            CheckStatus::Ready
        );
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains(&secret));
        assert!(!report.to_text().contains(&secret));
        let preview = report.preview.unwrap();
        assert!(!preview.fragment.contains(&secret));
        assert!(preview.fragment.contains("{file:"));
        assert!(
            preview
                .steps
                .iter()
                .any(|step| step.title.contains("Keep the existing"))
        );
        assert!(!preview.steps.iter().any(|step| {
            step.command
                .as_deref()
                .is_some_and(|c| c.contains("openssl"))
        }));
    }

    #[cfg(unix)]
    #[test]
    fn unsafe_token_files_are_reported_without_reading_them_aloud() {
        use std::os::unix::fs::PermissionsExt;

        let loose = Scratch::new("token-loose");
        fs::create_dir_all(loose.config_dir()).unwrap();
        write_mode(&loose.token_path(), &secret(), 0o644);
        let facts = inspect_token(&loose.token_path());
        assert_eq!(facts.state, TokenState::Insecure);
        assert_eq!(facts.issue, Some(TokenIssue::Permissions));

        let link = Scratch::new("token-link");
        let target = link.root.join("target-token");
        write_private(&target, &secret());
        fs::create_dir_all(link.config_dir()).unwrap();
        std::os::unix::fs::symlink(&target, link.token_path()).unwrap();
        let facts = inspect_token(&link.token_path());
        assert_eq!(facts.issue, Some(TokenIssue::Symlink));
        assert!(facts.reason.unwrap().contains("symbolic link"));

        let folder = Scratch::new("token-folder");
        fs::create_dir_all(folder.token_path()).unwrap();
        assert_eq!(
            inspect_token(&folder.token_path()).issue,
            Some(TokenIssue::NotRegularFile)
        );

        let short = Scratch::new("token-short");
        fs::create_dir_all(short.config_dir()).unwrap();
        let marker = "not-a-valid-secret-xyz";
        write_private(&short.token_path(), marker);
        assert_eq!(
            inspect_token(&short.token_path()).issue,
            Some(TokenIssue::InvalidContent)
        );

        let report = inspection(&short, LiveMode::None);
        assert_eq!(
            check(&report, CheckId::ServiceToken).status,
            CheckStatus::Insecure
        );
        assert!(!report.to_text().contains(marker));
        fs::set_permissions(short.config_dir(), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            inspect_directory(&short.config_dir(), false).state,
            DirState::Private
        );
    }

    #[cfg(unix)]
    #[test]
    fn directory_policies_differ_for_token_and_data_folders() {
        use std::os::unix::fs::PermissionsExt;

        let scratch = Scratch::new("dirs");
        let dir = scratch.root.join("folder");
        fs::create_dir_all(&dir).unwrap();

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(inspect_directory(&dir, false).state, DirState::Private);
        assert_eq!(inspect_directory(&dir, true).state, DirState::Insecure);

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o775)).unwrap();
        assert_eq!(inspect_directory(&dir, false).state, DirState::Insecure);

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(inspect_directory(&dir, true).state, DirState::Private);

        assert_eq!(inspect_directory(&dir, false).mode, Some(0o700));
    }

    #[test]
    fn jsonc_keeps_strings_and_accepts_comments_and_trailing_commas() {
        let source = "\u{feff}{\n  // line comment\n  \"a\": \"http://host/*not a comment*/\",\n  \"b\": [1, 2,],\n}\n";
        let parsed = parse_jsonc(source).unwrap();
        assert!(parsed.has_comments);
        assert!(parsed.has_trailing_commas);
        assert_eq!(parsed.value["a"], "http://host/*not a comment*/");
        assert_eq!(parsed.value["b"].as_array().unwrap().len(), 2);

        assert!(parse_jsonc("/* unterminated").is_err());
        assert!(parse_jsonc("{\"a\": }").is_err());
        let plain = parse_jsonc("{\"a\": \"// still a string\"}").unwrap();
        assert!(!plain.has_comments);
        assert_eq!(plain.value["a"], "// still a string");
    }

    fn write_exact_config(scratch: &Scratch) -> SetupPaths {
        let paths = scratch.paths();
        let fragment = mcp_fragment(&paths, DEFAULT_EXTERNAL_PORT, DEFAULT_EDITOR_PORT).unwrap();
        fs::create_dir_all(scratch.opencode_dir()).unwrap();
        write_mode(
            &scratch.opencode_dir().join("opencode.json"),
            &fragment,
            0o600,
        );
        paths
    }

    #[test]
    fn an_exact_configuration_is_ready_but_still_needs_a_manual_merge() {
        let scratch = Scratch::new("config-exact");
        put_token(&scratch);
        write_exact_config(&scratch);
        let report = inspection(&scratch, LiveMode::None);
        let config = report.config.as_ref().unwrap();
        assert!(config.matches_expected);
        assert!(!config.has_comments);
        assert_eq!(
            check(&report, CheckId::OpenCodeConfig).status,
            CheckStatus::Ready
        );
        let preview = report.preview.unwrap();
        assert!(preview.manual_merge_required);
        assert!(!preview.fragment_is_complete_file);
        assert_eq!(
            preview.config_path,
            scratch.opencode_dir().join("opencode.json")
        );
        assert!(preview.notes.iter().any(|n| n.contains("mcp add --url")));
    }

    #[test]
    fn a_literal_token_in_the_config_is_flagged_without_echoing_it() {
        let scratch = Scratch::new("config-literal");
        let paths = scratch.paths();
        let secret = secret();
        let text = format!(
            "{{\"mcp\":{{\"servers\":{{\"{SERVER_NAME}\":{{\"type\":\"remote\",\"url\":\"{}\",\"oauth\":false,\"codemode\":false,\"protocol\":\"legacy\",\"headers\":{{\"Authorization\":\"Bearer {secret}\"}}}}}}}}}}",
            paths.external_url(DEFAULT_EXTERNAL_PORT)
        );
        fs::create_dir_all(scratch.opencode_dir()).unwrap();
        write_private(&scratch.opencode_dir().join("opencode.json"), &text);
        let report = inspection(&scratch, LiveMode::None);
        let server = report
            .config
            .as_ref()
            .unwrap()
            .existing_server
            .as_ref()
            .unwrap();
        assert!(!server.uses_token_file);
        assert_eq!(
            check(&report, CheckId::OpenCodeConfig).status,
            CheckStatus::Insecure
        );
        assert!(
            check(&report, CheckId::OpenCodeConfig)
                .summary
                .contains("literal token")
        );
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains(&secret));
        assert!(!report.to_text().contains(&secret));
    }

    #[test]
    fn missing_or_wrong_authorization_is_actionable_not_a_literal_secret() {
        let scratch = Scratch::new("config-no-auth");
        let paths = scratch.paths();
        let text = format!(
            "{{\"mcp\":{{\"servers\":{{\"{SERVER_NAME}\":{{\"type\":\"remote\",\"url\":\"{}\",\"oauth\":false,\"codemode\":false}}}}}}}}",
            paths.external_url(DEFAULT_EXTERNAL_PORT)
        );
        fs::create_dir_all(scratch.opencode_dir()).unwrap();
        write_private(&scratch.opencode_dir().join("opencode.json"), &text);
        let report = inspection(&scratch, LiveMode::None);
        let check = check(&report, CheckId::OpenCodeConfig);
        assert_eq!(check.status, CheckStatus::ActionNeeded);
        assert!(!check.summary.contains("literal token"));
        assert!(check.summary.contains("Authorization"));
    }

    #[test]
    fn jsonc_comments_are_preserved_by_offering_a_manual_merge() {
        let scratch = Scratch::new("config-comments");
        put_token(&scratch);
        fs::create_dir_all(scratch.opencode_dir()).unwrap();
        let text =
            "{\n  // keep this comment\n  \"theme\": \"dark\",\n  \"mcp\": {\"servers\": {}}\n}\n";
        write_private(&scratch.opencode_dir().join("opencode.jsonc"), text);
        let report = inspection(&scratch, LiveMode::None);
        let config = report.config.as_ref().unwrap();
        assert!(config.has_comments);
        assert_eq!(config.chosen, scratch.opencode_dir().join("opencode.jsonc"));
        assert_eq!(
            check(&report, CheckId::OpenCodeConfig).status,
            CheckStatus::ActionNeeded
        );
        let preview = report.preview.unwrap();
        assert!(preview.config_has_comments);
        assert!(preview.notes.iter().any(|n| n.contains("JSONC")));
        assert!(
            preview
                .steps
                .iter()
                .any(|step| step.body.contains("Keep every comment"))
        );
        assert_eq!(
            fs::read_to_string(scratch.opencode_dir().join("opencode.jsonc")).unwrap(),
            text
        );
    }

    #[test]
    fn the_fragment_is_valid_json_with_a_file_reference_and_no_secret() {
        let scratch = Scratch::new("fragment");
        let paths = scratch.paths();
        let fragment = mcp_fragment(&paths, 7444, DEFAULT_EDITOR_PORT).unwrap();
        let value: Value = serde_json::from_str(&fragment).unwrap();
        assert_eq!(
            value["mcp"]["servers"][SERVER_NAME]["url"],
            "http://127.0.0.1:7444/mcp"
        );
        assert_eq!(value["mcp"]["servers"][SERVER_NAME]["type"], "remote");
        assert_eq!(value["mcp"]["servers"][SERVER_NAME]["oauth"], false);
        assert_eq!(value["mcp"]["servers"][SERVER_NAME]["codemode"], false);
        assert_eq!(value["mcp"]["servers"][SERVER_NAME]["protocol"], "legacy");
        assert_eq!(
            value["mcp"]["servers"][SERVER_NAME]["headers"]["Authorization"],
            paths.token_reference()
        );
        assert!(!fragment.contains(&secret()));
        assert!(mcp_fragment(&paths, 0, DEFAULT_EDITOR_PORT).is_err());
        assert!(mcp_fragment(&paths, DEFAULT_EDITOR_PORT, DEFAULT_EDITOR_PORT).is_err());
    }

    #[test]
    fn missing_setup_preview_has_create_start_merge_and_verify_steps() {
        let scratch = Scratch::new("preview-missing");
        let report = inspection(&scratch, LiveMode::None);
        let preview = report.preview.unwrap();
        let titles: Vec<_> = preview.steps.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.iter().any(|t| t.contains("Create a private")));
        assert!(titles.iter().any(|t| t.contains("Start the headless")));
        assert!(titles.iter().any(|t| t.contains("Add the MCP server")));
        assert!(titles.iter().any(|t| t.contains("Verify")));
        let create = preview
            .steps
            .iter()
            .find(|s| s.title.contains("Create a private"))
            .unwrap();
        assert!(create.command.as_deref().unwrap().contains("set -C"));
        assert!(create.command.as_deref().unwrap().contains("openssl"));
        let start = preview
            .steps
            .iter()
            .find(|s| s.title.contains("Start the headless"))
            .unwrap();
        let command = start.command.as_deref().unwrap();
        assert!(command.contains("--serve"));
        assert!(command.contains("--port 7332"));
        assert!(command.contains("--token-file"));
        assert!(command.contains("--data-dir"));
        assert!(!preview.manual_merge_required);
        assert!(preview.fragment_is_complete_file);
        assert!(preview.notes.iter().any(|n| n.contains("off by default")));
        assert!(preview.notes.iter().any(|n| n.contains("no credits")));
    }

    #[test]
    fn insecure_permissions_offer_chmod_without_replacing_the_token() {
        let scratch = Scratch::new("preview-perms");
        fs::create_dir_all(scratch.config_dir()).unwrap();
        write_mode(&scratch.token_path(), &secret(), 0o644);
        let report = inspection(&scratch, LiveMode::None);
        let preview = report.preview.unwrap();
        let fix = preview
            .steps
            .iter()
            .find(|s| s.title.contains("Fix the service token"))
            .unwrap();
        assert!(fix.command.as_deref().unwrap().contains("chmod 600"));
        assert!(!preview.steps.iter().any(|s| {
            s.command
                .as_deref()
                .is_some_and(|c| c.contains("openssl") || c.contains("rm "))
        }));
    }

    #[test]
    fn shell_quoting_handles_spaces_and_quotes() {
        assert_eq!(shell_quote("simple/path"), "simple/path");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn token_creation_is_no_clobber_random_and_owner_only() {
        let first = Scratch::new("create-one");
        let paths = first.paths();
        let outcome = create_token(&paths, UserConsent::after_explicit_approval()).unwrap();
        assert!(outcome.created);
        assert_eq!(outcome.characters, 64);
        assert_eq!(outcome.mode, Some(0o600));
        let text = fs::read_to_string(&paths.token_path).unwrap();
        let token = text.trim();
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            inspect_directory(paths.token_path.parent().unwrap(), false).state,
            DirState::Private
        );

        let again = create_token(&paths, UserConsent::after_explicit_approval()).unwrap();
        assert!(!again.created);
        assert_eq!(fs::read_to_string(&paths.token_path).unwrap(), text);

        let second = Scratch::new("create-two");
        let other = create_token(&second.paths(), UserConsent::after_explicit_approval()).unwrap();
        assert!(other.created);
        assert_ne!(
            fs::read_to_string(&second.paths().token_path).unwrap(),
            text
        );
    }

    #[cfg(unix)]
    #[test]
    fn token_creation_refuses_symlinks_unsafe_files_and_unsafe_folders() {
        use std::os::unix::fs::PermissionsExt;

        let link = Scratch::new("create-link");
        let paths = link.paths();
        fs::create_dir_all(link.config_dir()).unwrap();
        let target = link.root.join("target");
        write_private(&target, &secret());
        std::os::unix::fs::symlink(&target, &paths.token_path).unwrap();
        assert!(matches!(
            create_token(&paths, UserConsent::after_explicit_approval()),
            Err(TokenError::Symlink(_))
        ));
        assert_eq!(fs::read_to_string(&target).unwrap(), secret());

        let loose = Scratch::new("create-loose");
        let paths = loose.paths();
        fs::create_dir_all(loose.config_dir()).unwrap();
        write_mode(&paths.token_path, &secret(), 0o644);
        assert!(matches!(
            create_token(&paths, UserConsent::after_explicit_approval()),
            Err(TokenError::Permissions(_))
        ));
        assert_eq!(
            fs::metadata(&paths.token_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );

        let folder = Scratch::new("create-folder");
        let paths = folder.paths();
        fs::create_dir_all(&paths.token_path).unwrap();
        assert!(matches!(
            create_token(&paths, UserConsent::after_explicit_approval()),
            Err(TokenError::NotRegularFile(_))
        ));

        let parent = Scratch::new("create-parent");
        let paths = parent.paths();
        fs::create_dir_all(parent.config_dir()).unwrap();
        fs::set_permissions(parent.config_dir(), fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(
            create_token(&paths, UserConsent::after_explicit_approval()),
            Err(TokenError::ParentInsecure(_))
        ));
        assert!(!paths.token_path.exists());

        let invalid = Scratch::new("create-invalid");
        let paths = invalid.paths();
        fs::create_dir_all(invalid.config_dir()).unwrap();
        write_private(&paths.token_path, "short\n");
        assert!(matches!(
            create_token(&paths, UserConsent::after_explicit_approval()),
            Err(TokenError::InvalidContent(_))
        ));
        assert_eq!(fs::read_to_string(&paths.token_path).unwrap(), "short\n");
    }

    #[cfg(unix)]
    fn fake_service(scratch: &Scratch, args_file: &Path) -> PathBuf {
        let script = scratch.root.join("bin/opendraw-service");
        let content = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ntrap 'exit 0' TERM\nwhile :; do sleep 1; done\n",
            args_file.display()
        );
        write_mode(&script, &content, 0o755);
        script
    }

    fn free_port() -> u16 {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap().port()
    }

    #[cfg(unix)]
    #[test]
    fn start_service_runs_a_child_with_the_safe_token_and_stops_it() {
        let scratch = Scratch::new("start-ok");
        let secret = put_token(&scratch);
        let token_text = fs::read_to_string(scratch.token_path()).unwrap();
        let args_file = scratch.root.join("args.txt");
        let mut paths = scratch.paths();
        paths.executable = fake_service(&scratch, &args_file);
        let port = free_port();
        let options = ServiceStartOptions {
            port,
            startup_grace: Duration::from_millis(500),
            ..Default::default()
        };
        // A parallel test process can briefly hold the fresh script open for writing, which
        // makes exec fail with ETXTBSY on Linux. Nothing has started in that case, so retry.
        let mut attempt = 0;
        let mut service = loop {
            match start_service(&paths, &options, StartConsent::after_explicit_approval()) {
                Ok(service) => break service,
                Err(StartError::Spawn(error))
                    if error.contains("Text file busy") && attempt < 20 =>
                {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error) => panic!("cannot start the fake service: {error}"),
            }
        };
        assert!(service.pid() > 0);
        assert_eq!(service.port(), port);
        assert_eq!(service.url(), format!("http://127.0.0.1:{port}/mcp"));
        assert!(service.is_running());

        for _ in 0..100 {
            if args_file.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let recorded = fs::read_to_string(&args_file).unwrap();
        assert!(recorded.contains("--serve"));
        assert!(recorded.contains("--port"));
        assert!(recorded.contains(&port.to_string()));
        assert!(recorded.contains("--token-file"));
        assert!(recorded.contains("--data-dir"));
        assert!(recorded.contains(&paths.token_path.display().to_string()));
        assert!(!recorded.contains(&secret));
        assert!(!recorded.contains("Authorization"));

        service.stop(Duration::from_secs(2)).unwrap();
        assert!(!service.is_running());
        assert_eq!(
            fs::read_to_string(scratch.token_path()).unwrap(),
            token_text
        );
    }

    #[test]
    fn start_service_refuses_before_spawning_when_setup_is_unsafe() {
        let scratch = Scratch::new("start-refuse");
        let options = ServiceStartOptions {
            port: free_port(),
            ..Default::default()
        };
        let paths = scratch.paths();
        assert!(matches!(
            start_service(&paths, &options, StartConsent::after_explicit_approval()),
            Err(StartError::TokenMissing(_))
        ));

        put_token(&scratch);
        let mut paths = scratch.paths();
        paths.executable = PathBuf::from("/definitely/missing/opendraw");
        assert!(matches!(
            start_service(&paths, &options, StartConsent::after_explicit_approval()),
            Err(StartError::ProgramMissing(_))
        ));

        let loose = Scratch::new("start-loose");
        fs::create_dir_all(loose.config_dir()).unwrap();
        write_mode(&loose.token_path(), &secret(), 0o644);
        assert!(matches!(
            start_service(
                &loose.paths(),
                &options,
                StartConsent::after_explicit_approval()
            ),
            Err(StartError::TokenUnsafe(_))
        ));

        let data = Scratch::new("start-data");
        put_token(&data);
        fs::create_dir_all(&data.paths().data_dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&data.paths().data_dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut paths = data.paths();
        paths.executable = PathBuf::from("/bin/true");
        assert!(matches!(
            start_service(&paths, &options, StartConsent::after_explicit_approval()),
            Err(StartError::DataDirUnsafe(_))
        ));
    }

    #[test]
    fn start_service_refuses_the_editor_port_and_a_busy_port() {
        let scratch = Scratch::new("start-port");
        put_token(&scratch);
        let mut paths = scratch.paths();
        paths.executable = PathBuf::from("/bin/true");
        for port in [0, DEFAULT_EDITOR_PORT] {
            let options = ServiceStartOptions {
                port,
                ..Default::default()
            };
            assert!(matches!(
                start_service(&paths, &options, StartConsent::after_explicit_approval()),
                Err(StartError::InvalidPort(_))
            ));
        }

        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let options = ServiceStartOptions {
            port,
            startup_grace: Duration::from_millis(100),
            ..Default::default()
        };
        assert_eq!(
            start_service(&paths, &options, StartConsent::after_explicit_approval()).unwrap_err(),
            StartError::PortInUse(port)
        );
        drop(listener);
    }

    #[cfg(unix)]
    #[test]
    fn start_service_reports_an_immediate_exit() {
        let scratch = Scratch::new("start-exit");
        put_token(&scratch);
        let mut paths = scratch.paths();
        paths.executable = PathBuf::from("/bin/false");
        let options = ServiceStartOptions {
            port: free_port(),
            startup_grace: Duration::from_millis(500),
            ..Default::default()
        };
        assert!(matches!(
            start_service(&paths, &options, StartConsent::after_explicit_approval()),
            Err(StartError::Exited { code: Some(1) })
        ));
    }

    #[test]
    fn live_probes_are_opt_in_per_probe_and_authenticated_means_connected() {
        let scratch = Scratch::new("live");
        let secret = put_token(&scratch);
        let command = CountCommand::new(Ok(CommandOutput {
            success: true,
            stdout: "1.2.3\n".into(),
            stderr: String::new(),
        }));
        let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
            server_name: SERVER_NAME.into(),
        });
        let report = inspect_authenticated_with(
            &scratch.env(),
            &InspectionConfig {
                opencode_program: Some(fake_cli(&scratch)),
                live: LiveMode::Both,
                ..Default::default()
            },
            AuthenticatedProbeConsent::after_explicit_approval(),
            Some(&command),
            Some(&endpoint),
        );
        assert_eq!(command.calls.load(Ordering::Relaxed), 1);
        assert_eq!(endpoint.calls.load(Ordering::Relaxed), 1);
        assert!(report.probe_authenticated);
        assert_eq!(*endpoint.seen_token.lock().unwrap(), Some(secret.clone()));
        assert!(
            check(&report, CheckId::OpenCodeCli)
                .detail
                .as_deref()
                .unwrap()
                .contains("1.2.3")
        );
        assert_eq!(
            check(&report, CheckId::ExternalService).status,
            CheckStatus::Ready
        );
        assert!(
            check(&report, CheckId::ExternalService)
                .summary
                .contains("authenticated MCP initialize")
        );
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains(&secret));
    }

    #[test]
    fn ordinary_live_check_never_sends_the_token_to_a_listener() {
        let scratch = Scratch::new("ordinary-no-token");
        let secret = put_token(&scratch);
        let (port, handle) = serve_once(http_response("401 Unauthorized", ""));
        let report = inspect(
            &scratch.env(),
            &InspectionConfig {
                external_port: port,
                live: LiveMode::Endpoint,
                ..Default::default()
            },
        );
        let request = handle.join().unwrap();
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        assert!(!request.contains(&secret));
        assert!(!report.probe_authenticated);
        assert_eq!(
            report.service_probe,
            Some(ServiceReachability::AuthenticationUnverified {
                reason: "HTTP 401 without a token".into()
            })
        );
        let service = check(&report, CheckId::ExternalService);
        assert_eq!(service.status, CheckStatus::Unknown);
        assert!(service.summary.contains("unverified"));
        assert!(!service.summary.contains("connected"));
        assert!(service.hint.as_deref().unwrap().contains("separate"));
    }

    #[test]
    fn consented_authentication_without_a_safe_token_sends_nothing() {
        let scratch = Scratch::new("auth-no-token");
        let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
            server_name: SERVER_NAME.into(),
        });
        let report = inspect_authenticated_with(
            &scratch.env(),
            &InspectionConfig {
                live: LiveMode::Endpoint,
                ..Default::default()
            },
            AuthenticatedProbeConsent::after_explicit_approval(),
            None,
            Some(&endpoint),
        );
        assert_eq!(endpoint.calls.load(Ordering::Relaxed), 0);
        assert!(report.service_probe.is_none());
        assert!(!report.probe_authenticated);
        let service = check(&report, CheckId::ExternalService);
        assert_eq!(service.status, CheckStatus::ActionNeeded);
        assert!(service.summary.contains("needs a valid token"));
    }

    #[test]
    fn each_probe_distinguishes_the_endpoint_states() {
        let cases = [
            (
                ServiceReachability::AuthenticationUnverified {
                    reason: "HTTP 401 without a token".into(),
                },
                CheckStatus::Unknown,
                "unverified",
            ),
            (
                ServiceReachability::TokenRejected,
                CheckStatus::ActionNeeded,
                "rejected",
            ),
            (
                ServiceReachability::NotListening,
                CheckStatus::ActionNeeded,
                "Nothing",
            ),
            (
                ServiceReachability::PortOccupiedUnverified {
                    reason: "HTTP 404 from the MCP port".into(),
                },
                CheckStatus::Unknown,
                "unverified",
            ),
            (
                ServiceReachability::Failed {
                    reason: "timeout".into(),
                },
                CheckStatus::Unknown,
                "did not complete",
            ),
        ];
        for (state, expected, word) in cases {
            let scratch = Scratch::new("states");
            put_token(&scratch);
            let endpoint = CountEndpoint::new(state);
            let command = CountCommand::new(Ok(CommandOutput {
                success: true,
                stdout: "1\n".into(),
                stderr: String::new(),
            }));
            let report = inspect_with(
                &scratch.env(),
                &InspectionConfig {
                    live: LiveMode::Endpoint,
                    ..Default::default()
                },
                Some(&command),
                Some(&endpoint),
            );
            let service = check(&report, CheckId::ExternalService);
            assert_eq!(service.status, expected, "{word}");
            assert!(service.summary.contains(word), "{}", service.summary);
            assert_eq!(command.calls.load(Ordering::Relaxed), 0);
            assert_eq!(endpoint.calls.load(Ordering::Relaxed), 1);
            assert_eq!(*endpoint.seen_token.lock().unwrap(), None);
            assert!(!report.probe_authenticated);
        }
    }

    #[test]
    fn an_unauthenticated_initialize_is_not_called_connected() {
        let scratch = Scratch::new("no-token-probe");
        put_token(&scratch);
        let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
            server_name: SERVER_NAME.into(),
        });
        let report = inspect_with(
            &scratch.env(),
            &InspectionConfig {
                live: LiveMode::Endpoint,
                ..Default::default()
            },
            None,
            Some(&endpoint),
        );
        assert_eq!(*endpoint.seen_token.lock().unwrap(), None);
        assert!(!report.probe_authenticated);
        let service = check(&report, CheckId::ExternalService);
        assert_eq!(service.status, CheckStatus::Unknown);
        assert!(service.summary.contains("unverified"));
        assert!(!service.summary.contains("connected"));
        assert_eq!(
            report.service_probe,
            Some(ServiceReachability::PortOccupiedUnverified {
                reason: "the MCP initialize succeeded without a token; the documented service requires one".into()
            })
        );
    }

    #[test]
    fn a_cli_only_check_does_not_touch_the_network() {
        let scratch = Scratch::new("cli-only");
        let command = CountCommand::new(Ok(CommandOutput {
            success: true,
            stdout: "1\n".into(),
            stderr: String::new(),
        }));
        let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
            server_name: SERVER_NAME.into(),
        });
        let report = inspect_with(
            &scratch.env(),
            &InspectionConfig {
                opencode_program: Some(fake_cli(&scratch)),
                live: LiveMode::Cli,
                ..Default::default()
            },
            Some(&command),
            Some(&endpoint),
        );
        assert_eq!(command.calls.load(Ordering::Relaxed), 1);
        assert_eq!(endpoint.calls.load(Ordering::Relaxed), 0);
        assert!(report.service_probe.is_none());
    }

    #[test]
    fn editor_port_and_zero_port_are_refused() {
        for port in [0, DEFAULT_EDITOR_PORT] {
            let scratch = Scratch::new("ports");
            let report = inspect(
                &scratch.env(),
                &InspectionConfig {
                    external_port: port,
                    ..Default::default()
                },
            );
            assert_eq!(
                check(&report, CheckId::ExternalService).status,
                CheckStatus::Insecure
            );
            assert!(report.preview.is_none());
            assert!(report.preview_error.is_some());
        }
    }

    #[test]
    fn status_lines_are_plain_and_serialisation_is_snake_case() {
        let scratch = Scratch::new("status");
        let report = inspection(&scratch, LiveMode::None);
        let text = report.to_text();
        assert!(text.contains("ACTION"));
        assert!(text.contains("Service token"));
        assert!(text.contains("->"));
        let value = serde_json::to_value(CheckStatus::ActionNeeded).unwrap();
        assert_eq!(value, "action_needed");
        let value = serde_json::to_value(CheckId::OpenCodeConfig).unwrap();
        assert_eq!(value, "open_code_config");
    }

    #[test]
    fn opencode_config_override_wins_and_is_noted() {
        let scratch = Scratch::new("override");
        put_token(&scratch);
        let custom = scratch.root.join("custom/opencode.jsonc");
        fs::create_dir_all(custom.parent().unwrap()).unwrap();
        write_private(&custom, "{\"mcp\":{\"servers\":{}}}");
        let mut env = scratch.env();
        env.opencode_config = Some(custom.clone());
        let report = inspect(&env, &InspectionConfig::default());
        let config = report.config.as_ref().unwrap();
        assert_eq!(config.source, ConfigSource::EnvironmentOverride);
        assert_eq!(config.chosen, custom);
        let preview = report.preview.unwrap();
        assert!(preview.notes.iter().any(|n| n.contains("OPENCODE_CONFIG")));
    }

    #[test]
    fn multiple_config_files_are_listed_and_noted() {
        let scratch = Scratch::new("multiple");
        put_token(&scratch);
        fs::create_dir_all(scratch.opencode_dir()).unwrap();
        write_private(&scratch.opencode_dir().join("opencode.jsonc"), "{}");
        write_private(&scratch.opencode_dir().join("opencode.json"), "{}");
        let report = inspection(&scratch, LiveMode::None);
        let config = report.config.as_ref().unwrap();
        assert_eq!(
            config
                .candidates
                .iter()
                .filter(|c| c.kind != ConfigFileKind::Missing)
                .count(),
            2
        );
        assert_eq!(config.chosen, scratch.opencode_dir().join("opencode.jsonc"));
        assert!(
            report
                .preview
                .unwrap()
                .notes
                .iter()
                .any(|n| n.contains("More than one"))
        );
    }

    #[test]
    fn spawn_inspection_runs_off_the_calling_thread() {
        let scratch = Scratch::new("spawn");
        let handle = spawn_inspection(scratch.env(), InspectionConfig::default()).unwrap();
        let report = handle.join().unwrap();
        assert!(report.paths.is_some());
        assert!(report.preview.is_some());
    }

    fn http_response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn serve_once(response: String) -> (u16, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, BufReader, Read as _, Write as _};

        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            let mut content_length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap_or(0);
                }
                request.push_str(&line);
            }
            if content_length > 0 {
                let mut body = vec![0_u8; content_length];
                reader.read_exact(&mut body).unwrap();
                request.push_str(&String::from_utf8_lossy(&body));
            }
            let mut writer = stream;
            writer.write_all(response.as_bytes()).unwrap();
            writer.flush().unwrap();
            request
        });
        (port, handle)
    }

    #[test]
    fn system_probe_authenticates_only_an_identifying_mcp_server() {
        let body = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"serverInfo\":{\"name\":\"opendraw-headless\"}}}";
        let (port, handle) = serve_once(http_response("200 OK", body));
        let secret = secret();
        let result =
            SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret), Duration::from_secs(2));
        assert_eq!(
            result,
            ServiceReachability::Authenticated {
                server_name: SERVER_NAME.into()
            }
        );
        let request = handle.join().unwrap();
        assert!(request.starts_with("POST /mcp HTTP/1.1"));
        assert!(request.contains("Authorization: Bearer "));
        assert!(request.contains(&secret));
        assert!(request.contains("\"method\":\"initialize\""));
    }

    #[test]
    fn system_probe_distinguishes_unauthorized_and_unverified_ports() {
        let (port, handle) = serve_once(http_response("401 Unauthorized", ""));
        assert_eq!(
            SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2)),
            ServiceReachability::TokenRejected
        );
        handle.join().unwrap();

        let (port, handle) = serve_once(http_response(
            "200 OK",
            "{\"result\":{\"serverInfo\":{\"name\":\"another-service\"}}}",
        ));
        let result =
            SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2));
        assert!(matches!(
            result,
            ServiceReachability::PortOccupiedUnverified { .. }
        ));
        handle.join().unwrap();

        let (port, handle) = serve_once(http_response("200 OK", "not json"));
        let result =
            SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2));
        assert!(matches!(
            result,
            ServiceReachability::PortOccupiedUnverified { .. }
        ));
        handle.join().unwrap();

        let (port, handle) = serve_once("NOT HTTP AT ALL\r\n\r\n".into());
        let result =
            SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2));
        assert!(matches!(
            result,
            ServiceReachability::PortOccupiedUnverified { .. }
        ));
        handle.join().unwrap();
    }

    #[test]
    fn system_probe_reports_a_closed_port_as_not_listening() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert_eq!(
            SystemEndpointProbe.probe("127.0.0.1", port, None, Duration::from_millis(500)),
            ServiceReachability::NotListening
        );
        assert!(matches!(
            SystemEndpointProbe.probe("example.com", port, None, Duration::from_millis(500)),
            ServiceReachability::Failed { .. }
        ));
    }

    #[test]
    fn mcp_server_identity_is_read_from_json_and_sse() {
        let json = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"serverInfo\":{\"name\":\"opendraw-headless\"}}}";
        assert_eq!(mcp_server_name(json).as_deref(), Some(SERVER_NAME));
        let sse = "event: message\ndata: {\"result\":{\"serverInfo\":{\"name\":\"opendraw-headless\"}}}\n\n";
        assert_eq!(mcp_server_name(sse).as_deref(), Some(SERVER_NAME));
        assert_eq!(mcp_server_name("{\"result\":{}}"), None);
        assert_eq!(mcp_server_name("not mcp"), None);
    }
}

#[cfg(test)]
mod platform_tests {
    use super::*;

    fn exts(value: Option<&str>) -> Vec<String> {
        parse_pathext(value.map(OsStr::new))
    }

    #[test]
    fn pathext_defaults_to_the_windows_list_when_unset_or_blank() {
        let defaults = vec![".com", ".exe", ".bat", ".cmd"];
        assert_eq!(exts(None), defaults);
        assert_eq!(exts(Some("  ")), defaults);
    }

    #[test]
    fn pathext_is_lower_cased_and_ignores_junk_entries() {
        assert_eq!(
            exts(Some(".EXE; .CMD ;;PS1;.Bat")),
            vec![".exe", ".cmd", ".bat"]
        );
    }

    #[test]
    fn windows_programs_are_files_with_a_pathext_extension_whatever_their_mode() {
        let pathext = exts(None);
        let file = FileFacts {
            is_file: true,
            unix_mode: None,
        };
        assert!(is_program_file(
            file,
            OsStr::new("opencode.cmd"),
            &pathext,
            true
        ));
        assert!(is_program_file(
            file,
            OsStr::new("ffmpeg.EXE"),
            &pathext,
            true
        ));
        assert!(is_program_file(file, OsStr::new("run.bat"), &pathext, true));
        assert!(!is_program_file(
            file,
            OsStr::new("notes.txt"),
            &pathext,
            true
        ));
        assert!(!is_program_file(
            file,
            OsStr::new("opencode"),
            &pathext,
            true
        ));
        // A mode without execute bits does not stop a Windows program.
        let plain = FileFacts {
            is_file: true,
            unix_mode: Some(0o644),
        };
        assert!(is_program_file(
            plain,
            OsStr::new("opencode.exe"),
            &pathext,
            true
        ));
    }

    #[test]
    fn directories_are_never_programs() {
        let pathext = exts(None);
        let dir = FileFacts {
            is_file: false,
            unix_mode: Some(0o755),
        };
        assert!(!is_program_file(
            dir,
            OsStr::new("opencode.cmd"),
            &pathext,
            true
        ));
        assert!(!is_program_file(
            dir,
            OsStr::new("opencode"),
            &pathext,
            false
        ));
    }

    #[test]
    fn unix_programs_need_an_execute_bit() {
        let pathext = exts(None);
        let runnable = FileFacts {
            is_file: true,
            unix_mode: Some(0o755),
        };
        let readable = FileFacts {
            is_file: true,
            unix_mode: Some(0o644),
        };
        let unknown = FileFacts {
            is_file: true,
            unix_mode: None,
        };
        assert!(is_program_file(
            runnable,
            OsStr::new("opencode"),
            &pathext,
            false
        ));
        assert!(!is_program_file(
            readable,
            OsStr::new("opencode"),
            &pathext,
            false
        ));
        assert!(!is_program_file(
            unknown,
            OsStr::new("opencode"),
            &pathext,
            false
        ));
    }

    #[test]
    fn windows_candidates_try_the_name_as_typed_then_each_extension() {
        let pathext = exts(Some(".EXE;.CMD"));
        assert_eq!(
            candidate_names("opencode", &pathext, true),
            vec!["opencode", "opencode.exe", "opencode.cmd"]
        );
        assert_eq!(
            candidate_names("opencode", &pathext, false),
            vec!["opencode"]
        );
    }

    fn fake_files(files: &[(PathBuf, FileFacts)]) -> impl Fn(&Path) -> Option<FileFacts> + use<> {
        let table: Vec<(PathBuf, FileFacts)> = files.to_vec();
        move |path: &Path| {
            table
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, facts)| *facts)
        }
    }

    #[test]
    fn find_program_with_finds_a_cmd_shim_on_windows_and_skips_other_directories() {
        // Relative folders keep the list valid on every platform: a colon in a drive letter would
        // split on Unix.
        let dirs = ["tools", "npm", "bin"];
        let joined = std::env::join_paths(dirs.map(PathBuf::from)).unwrap();
        let file = FileFacts {
            is_file: true,
            unix_mode: None,
        };
        let dir = FileFacts {
            is_file: false,
            unix_mode: None,
        };
        let facts = fake_files(&[
            (Path::new("tools").join("opencode"), file),
            (Path::new("npm").join("opencode.cmd"), file),
            (Path::new("npm").join("notes"), file),
            (Path::new("bin").join("opencode.exe"), dir),
        ]);
        let found = find_program_with(Some(&joined), "opencode", None, true, &facts);
        assert_eq!(found, Some(Path::new("npm").join("opencode.cmd")));
        assert_eq!(
            find_program_with(Some(&joined), "missing", None, true, &facts),
            None
        );
        assert_eq!(
            find_program_with(None, "opencode", None, true, &facts),
            None
        );
    }

    #[test]
    fn find_program_with_uses_the_unix_execute_bit_off_windows() {
        let dirs = ["/a", "/b"];
        let joined = std::env::join_paths(dirs.map(PathBuf::from)).unwrap();
        let facts = fake_files(&[
            (
                Path::new("/a").join("opencode"),
                FileFacts {
                    is_file: true,
                    unix_mode: Some(0o644),
                },
            ),
            (
                Path::new("/b").join("opencode"),
                FileFacts {
                    is_file: true,
                    unix_mode: Some(0o755),
                },
            ),
        ]);
        assert_eq!(
            find_program_with(Some(&joined), "opencode", None, false, &facts),
            Some(Path::new("/b").join("opencode"))
        );
    }

    #[test]
    fn a_private_mode_check_passes_without_a_mode_and_fails_on_shared_bits() {
        assert!(mode_is_private(None, 0o077));
        assert!(mode_is_private(Some(0o600), 0o077));
        assert!(mode_is_private(Some(0o700), 0o077));
        assert!(!mode_is_private(Some(0o640), 0o077));
        assert!(!mode_is_private(Some(0o775), 0o077));
        // The token folder may be read by its group, but not written by others.
        assert!(mode_is_private(Some(0o750), 0o022));
        assert!(!mode_is_private(Some(0o757), 0o022));
    }

    #[test]
    fn privacy_is_described_by_the_mode_or_by_the_windows_profile() {
        assert_eq!(privacy_label(Some(0o600)), "owner-only");
        assert_eq!(privacy_label(None), WINDOWS_PROFILE_NOTE);
        assert!(WINDOWS_PROFILE_NOTE.starts_with("Windows:"));
    }
}
