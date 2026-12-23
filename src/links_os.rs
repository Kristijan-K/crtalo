//! Native OS resolution and non-blocking launch for element links.
//!
//! Security invariants:
//! - Never invoke a shell (`sh -c` / `cmd /C`). Every spawn uses an explicit argv.
//! - Canonicalize local paths before project-boundary checks (prevents symlink escapes).
//! - Never hand executable or dangerous launcher files to a generic OS opener that runs them.
//! - All file-editor spawns run off the UI thread with `wait_timeout` error reporting.

use crate::ai::{EditorMode, LinkSettings, SharedWake, wake};
use crate::links;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;
use wait_timeout::ChildExt;

const SPAWN_CHECK_TIMEOUT: Duration = Duration::from_millis(1500);
const MAX_STDERR_BYTES: usize = 4096;

/// Result of resolving a `LinkTarget::File` against the drawing and project root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedFile {
    pub canonical: PathBuf,
    pub within_project: bool,
    pub is_executable: bool,
    pub is_dangerous_ext: bool,
    pub is_text_like: bool,
}

/// Explicit argv invocation (never shell-interpreted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorInvocation {
    pub display_name: String,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub uses_generic_opener: bool,
}

impl EditorInvocation {
    pub fn command_preview(&self) -> String {
        let mut parts = vec![self.program.display().to_string()];
        for a in &self.args {
            parts.push(a.to_string_lossy().into_owned());
        }
        parts.join(" ")
    }
}

/// Typed errors returned when resolving a local file link or editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkOpenError {
    UnsavedDocumentForRelativePath,
    NotFound { attempted: Vec<PathBuf> },
    IsDirectory { path: PathBuf },
    NotRegularFile { path: PathBuf },
    InvalidPath(String),
    EditorNotFound(String),
    ExecutableRequiresExplicitEditor(PathBuf),
}

impl LinkOpenError {
    pub fn message(&self) -> String {
        match self {
            Self::UnsavedDocumentForRelativePath => {
                "Save this drawing first to open relative file links.".into()
            }
            Self::NotFound { attempted } => {
                let first = attempted
                    .first()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                format!("File not found: {first}")
            }
            Self::IsDirectory { path } => {
                format!("That link points to a folder, not a file: {}", path.display())
            }
            Self::NotRegularFile { path } => {
                format!("Cannot open special file: {}", path.display())
            }
            Self::InvalidPath(msg) => msg.clone(),
            Self::EditorNotFound(msg) => msg.clone(),
            Self::ExecutableRequiresExplicitEditor(path) => format!(
                "Refused to run {} with the generic OS opener. Choose a file editor in Settings → Links.",
                path.display()
            ),
        }
    }
}

/// Outcome sent back from the background spawn worker to `AppState`.
#[derive(Clone, Debug)]
pub struct LaunchOutcome {
    pub element_id: String,
    pub result: Result<String, String>,
}

/// Environment lookup seam so editor resolution is unit-testable without mutating process env.
pub trait EnvProbe {
    fn var(&self, name: &str) -> Option<String>;
    fn find_in_path(&self, bin: &str) -> Option<PathBuf>;
    fn query_default_text_desktop(&self) -> Option<PathBuf>;
}

pub struct SystemEnv;

impl EnvProbe for SystemEnv {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|s| !s.trim().is_empty())
    }

    fn find_in_path(&self, bin: &str) -> Option<PathBuf> {
        let candidate = Path::new(bin);
        if candidate.is_absolute() && is_runnable_file(candidate) {
            return Some(candidate.to_path_buf());
        }
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(bin);
            if is_runnable_file(&p) {
                return Some(p);
            }
            #[cfg(windows)]
            {
                for ext in ["exe", "cmd", "bat"] {
                    let pe = dir.join(format!("{bin}.{ext}"));
                    if is_runnable_file(&pe) {
                        return Some(pe);
                    }
                }
            }
        }
        None
    }

    fn query_default_text_desktop(&self) -> Option<PathBuf> {
        #[cfg(target_os = "linux")]
        {
            let mut cmd = Command::new("xdg-mime");
            cmd.args(["query", "default", "text/plain"])
                .stdin(Stdio::null())
                .stderr(Stdio::null());
            let out = cmd.output().ok()?;
            if !out.status.success() {
                return None;
            }
            let desktop_name = String::from_utf8(out.stdout).ok()?.trim().to_string();
            if desktop_name.is_empty() || desktop_name.contains('/') || desktop_name.contains("..")
            {
                return None;
            }
            locate_desktop_file(&desktop_name)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

fn is_runnable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn is_file_executable(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

fn sniff_is_text(path: &Path) -> bool {
    if links::is_text_extension(path) {
        return true;
    }
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 512];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    if n == 0 {
        return true;
    }
    !buf[..n].contains(&0) && std::str::from_utf8(&buf[..n]).is_ok()
}

/// Resolves a `LinkTarget::File` path relative to the drawing directory or project root,
/// canonicalizes it, and computes trust metadata.
pub fn resolve_file_path(
    raw_path: &str,
    drawing_file: Option<&Path>,
    home_dir: Option<&Path>,
) -> Result<ResolvedFile, LinkOpenError> {
    if links::is_unc_or_device_path(raw_path) {
        return Err(LinkOpenError::InvalidPath(
            "Network (UNC) and device paths are not allowed.".into(),
        ));
    }
    let drawing_dir = drawing_file.and_then(|f| f.parent());
    let project_root = drawing_file.and_then(crate::app::projects::project_root_for);

    let mut candidates = Vec::new();
    if let Some(rest) = raw_path
        .strip_prefix("~/")
        .or_else(|| raw_path.strip_prefix(r"~\"))
    {
        let Some(home) = home_dir else {
            return Err(LinkOpenError::InvalidPath(
                "Could not determine home directory for ~/ path.".into(),
            ));
        };
        candidates.push(home.join(rest));
    } else if raw_path == "~" {
        let Some(home) = home_dir else {
            return Err(LinkOpenError::InvalidPath(
                "Could not determine home directory.".into(),
            ));
        };
        candidates.push(home.to_path_buf());
    } else if Path::new(raw_path).is_absolute() {
        candidates.push(PathBuf::from(raw_path));
    } else {
        let Some(dir) = drawing_dir else {
            return Err(LinkOpenError::UnsavedDocumentForRelativePath);
        };
        candidates.push(dir.join(raw_path));
        if let Some(ref root) = project_root
            && root != dir
        {
            candidates.push(root.join(raw_path));
        }
    }

    let mut found = None;
    for candidate in &candidates {
        if let Ok(meta) = fs::metadata(candidate) {
            if meta.is_dir() {
                return Err(LinkOpenError::IsDirectory {
                    path: candidate.clone(),
                });
            }
            if !meta.is_file() {
                return Err(LinkOpenError::NotRegularFile {
                    path: candidate.clone(),
                });
            }
            found = Some((candidate.clone(), meta));
            break;
        }
    }
    let Some((matched, meta)) = found else {
        return Err(LinkOpenError::NotFound {
            attempted: candidates,
        });
    };

    let canonical = fs::canonicalize(&matched)
        .map_err(|e| LinkOpenError::InvalidPath(format!("Cannot resolve path: {e}")))?;

    let boundary = project_root
        .as_deref()
        .or(drawing_dir)
        .and_then(|p| fs::canonicalize(p).ok());
    let within_project = boundary
        .as_deref()
        .is_some_and(|root| canonical.starts_with(root));

    let is_executable = is_file_executable(&meta);
    let is_dangerous_ext = links::is_dangerous_extension(&canonical);
    let is_text_like = sniff_is_text(&canonical);

    Ok(ResolvedFile {
        canonical,
        within_project,
        is_executable,
        is_dangerous_ext,
        is_text_like,
    })
}

/// Checks if a resolved file should trigger a confirmation dialog before opening.
pub fn needs_file_confirmation(
    resolved: &ResolvedFile,
    settings: &LinkSettings,
    is_collab_active: bool,
) -> bool {
    is_collab_active
        || resolved.is_executable
        || resolved.is_dangerous_ext
        || (settings.confirm_external_files && !resolved.within_project)
}

/// Resolves which program & argv will open `file` according to `settings`.
pub fn resolve_editor(
    file: &ResolvedFile,
    line: Option<u32>,
    column: Option<u32>,
    end_line: Option<u32>,
    settings: &LinkSettings,
    env: &dyn EnvProbe,
) -> Result<EditorInvocation, LinkOpenError> {
    let path_str = file.canonical.to_string_lossy().into_owned();
    let must_avoid_generic_opener = file.is_executable || file.is_dangerous_ext;

    match settings.editor_mode {
        EditorMode::VsCode => {
            build_vscode_like(env, &["code", "code-insiders", "codium"], "VS Code", &path_str, line, column)
        }
        EditorMode::Cursor => build_vscode_like(env, &["cursor"], "Cursor", &path_str, line, column),
        EditorMode::Zed => build_colon_loc_editor(env, &["zed", "zeditor"], "Zed", &path_str, line, column),
        EditorMode::Sublime => {
            build_colon_loc_editor(env, &["subl", "sublime_text"], "Sublime Text", &path_str, line, column)
        }
        EditorMode::JetBrains => build_jetbrains(env, &path_str, line, column),
        EditorMode::NeovimTerminal => build_terminal_editor(env, "nvim", "Neovim", &path_str, line, column),
        EditorMode::HelixTerminal => build_terminal_editor(env, "hx", "Helix", &path_str, line, column),
        EditorMode::Custom => build_custom_editor(env, settings, &path_str, line, column, end_line),
        EditorMode::SystemDefault => {
            resolve_system_default_editor(file, env, must_avoid_generic_opener)
        }
        EditorMode::Auto => {
            // 1. Try a recognized GUI editor from $VISUAL / $EDITOR (supports line/col jump).
            if let Some(inv) = try_env_gui_editor(env, &path_str, line, column) {
                return Ok(inv);
            }
            // 2. Fall back to the OS default file editor (`text/plain` handler / `open -t`).
            resolve_system_default_editor(file, env, must_avoid_generic_opener)
        }
    }
}

fn format_path_loc(path: &str, line: Option<u32>, column: Option<u32>) -> String {
    match (line, column) {
        (Some(l), Some(c)) => format!("{path}:{l}:{c}"),
        (Some(l), None) => format!("{path}:{l}"),
        _ => path.to_string(),
    }
}

fn build_vscode_like(
    env: &dyn EnvProbe,
    bins: &[&str],
    display: &str,
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<EditorInvocation, LinkOpenError> {
    let program = bins
        .iter()
        .find_map(|b| env.find_in_path(b))
        .ok_or_else(|| LinkOpenError::EditorNotFound(format!("{display} was not found on PATH.")))?;
    let args = if line.is_some() {
        vec![OsString::from("--goto"), OsString::from(format_path_loc(path, line, column))]
    } else {
        vec![OsString::from(path)]
    };
    Ok(EditorInvocation {
        display_name: display.to_string(),
        program,
        args,
        uses_generic_opener: false,
    })
}

fn build_colon_loc_editor(
    env: &dyn EnvProbe,
    bins: &[&str],
    display: &str,
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<EditorInvocation, LinkOpenError> {
    let program = bins
        .iter()
        .find_map(|b| env.find_in_path(b))
        .ok_or_else(|| LinkOpenError::EditorNotFound(format!("{display} was not found on PATH.")))?;
    let args = vec![OsString::from(format_path_loc(path, line, column))];
    Ok(EditorInvocation {
        display_name: display.to_string(),
        program,
        args,
        uses_generic_opener: false,
    })
}

fn build_jetbrains(
    env: &dyn EnvProbe,
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<EditorInvocation, LinkOpenError> {
    let candidates = [
        ("idea", "IntelliJ IDEA"),
        ("rustrover", "RustRover"),
        ("webstorm", "WebStorm"),
        ("pycharm", "PyCharm"),
        ("goland", "GoLand"),
        ("clion", "CLion"),
    ];
    let (program, display) = candidates
        .iter()
        .find_map(|(b, name)| env.find_in_path(b).map(|p| (p, *name)))
        .ok_or_else(|| {
            LinkOpenError::EditorNotFound("No JetBrains IDE launcher was found on PATH.".into())
        })?;
    let mut args = Vec::new();
    if let Some(l) = line {
        args.push(OsString::from("--line"));
        args.push(OsString::from(l.to_string()));
        if let Some(c) = column {
            args.push(OsString::from("--column"));
            args.push(OsString::from(c.to_string()));
        }
    }
    args.push(OsString::from(path));
    Ok(EditorInvocation {
        display_name: display.to_string(),
        program,
        args,
        uses_generic_opener: false,
    })
}

fn build_terminal_editor(
    env: &dyn EnvProbe,
    editor_bin: &str,
    display: &str,
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<EditorInvocation, LinkOpenError> {
    let editor_path = env
        .find_in_path(editor_bin)
        .ok_or_else(|| LinkOpenError::EditorNotFound(format!("{display} was not found on PATH.")))?;
    let mut editor_args = Vec::new();
    match editor_bin {
        "nvim" => {
            if let Some(l) = line {
                let c = column.unwrap_or(1);
                editor_args.push(format!("+call cursor({l},{c})"));
            }
            editor_args.push("--".into());
            editor_args.push(path.to_string());
        }
        "hx" => {
            editor_args.push(format_path_loc(path, line, column));
        }
        _ => editor_args.push(path.to_string()),
    }

    if let Some(term) = find_terminal(env) {
        let mut args = Vec::new();
        let term_name = term
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if term_name == "gnome-terminal" {
            args.push(OsString::from("--"));
        } else if term_name != "xdg-terminal-exec" {
            args.push(OsString::from("-e"));
        }
        args.push(editor_path.into_os_string());
        for a in editor_args {
            args.push(OsString::from(a));
        }
        Ok(EditorInvocation {
            display_name: display.to_string(),
            program: term,
            args,
            uses_generic_opener: false,
        })
    } else {
        Err(LinkOpenError::EditorNotFound(format!(
            "No terminal emulator found to open {display}. Set $TERMINAL or choose a GUI editor in Settings → Links."
        )))
    }
}

fn find_terminal(env: &dyn EnvProbe) -> Option<PathBuf> {
    if let Some(term) = env.var("TERMINAL")
        && let Some(p) = env.find_in_path(term.trim())
    {
        return Some(p);
    }
    for bin in [
        "xdg-terminal-exec",
        "ghostty",
        "kitty",
        "alacritty",
        "foot",
        "wezterm",
        "gnome-terminal",
        "konsole",
        "xterm",
    ] {
        if let Some(p) = env.find_in_path(bin) {
            return Some(p);
        }
    }
    None
}

fn build_custom_editor(
    env: &dyn EnvProbe,
    settings: &LinkSettings,
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
    end_line: Option<u32>,
) -> Result<EditorInvocation, LinkOpenError> {
    let cmd = settings.custom_editor_cmd.trim();
    if cmd.is_empty() {
        return Err(LinkOpenError::EditorNotFound(
            "Custom editor command is empty. Set it in Settings → Links.".into(),
        ));
    }
    let program = env
        .find_in_path(cmd)
        .ok_or_else(|| LinkOpenError::EditorNotFound(format!("Editor not found: {cmd}")))?;
    let line_s = line.map_or_else(String::new, |v| v.to_string());
    let col_s = column.map_or_else(String::new, |v| v.to_string());
    let end_s = end_line.map_or_else(String::new, |v| v.to_string());
    let template = if settings.custom_editor_args.is_empty() {
        vec!["{path}".to_string()]
    } else {
        settings.custom_editor_args.clone()
    };
    let mut args = Vec::new();
    for tok in template {
        if (tok.contains("{line}") && line.is_none())
            || (tok.contains("{col}") && column.is_none())
            || (tok.contains("{end_line}") && end_line.is_none())
        {
            continue;
        }
        let expanded = tok
            .replace("{path}", path)
            .replace("{line}", &line_s)
            .replace("{col}", &col_s)
            .replace("{end_line}", &end_s);
        args.push(OsString::from(expanded));
    }
    if !args.iter().any(|a| a.to_string_lossy().contains(path)) {
        args.push(OsString::from(path));
    }
    Ok(EditorInvocation {
        display_name: cmd.to_string(),
        program,
        args,
        uses_generic_opener: false,
    })
}

/// Checks `$VISUAL` and `$EDITOR` for a recognized GUI editor. Terminal-only editors
/// (`nvim`, `vim`, `nano`, `hx`, etc.) are intentionally skipped in `Auto` mode so we
/// never spawn them headless.
fn try_env_gui_editor(
    env: &dyn EnvProbe,
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
) -> Option<EditorInvocation> {
    for var_name in ["VISUAL", "EDITOR"] {
        let Some(raw) = env.var(var_name) else {
            continue;
        };
        let first = raw.split_whitespace().next().unwrap_or("");
        let base = Path::new(first)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let inv = match base.as_str() {
            "code" | "code-insiders" | "codium" => {
                build_vscode_like(env, &[first], "VS Code", path, line, column).ok()
            }
            "cursor" => build_vscode_like(env, &[first], "Cursor", path, line, column).ok(),
            "windsurf" => build_vscode_like(env, &[first], "Windsurf", path, line, column).ok(),
            "antigravity" => {
                build_vscode_like(env, &[first], "Antigravity", path, line, column).ok()
            }
            "zed" | "zeditor" => build_colon_loc_editor(env, &[first], "Zed", path, line, column).ok(),
            "subl" | "sublime_text" => {
                build_colon_loc_editor(env, &[first], "Sublime Text", path, line, column).ok()
            }
            "kate" => env.find_in_path(first).map(|program| {
                let mut args = Vec::new();
                if let Some(l) = line {
                    args.push(OsString::from("--line"));
                    args.push(OsString::from(l.to_string()));
                    if let Some(c) = column {
                        args.push(OsString::from("--column"));
                        args.push(OsString::from(c.to_string()));
                    }
                }
                args.push(OsString::from("--"));
                args.push(OsString::from(path));
                EditorInvocation {
                    display_name: "Kate".into(),
                    program,
                    args,
                    uses_generic_opener: false,
                }
            }),
            "emacs" | "emacsclient" => env.find_in_path(first).map(|program| {
                let mut args = vec![OsString::from("--no-wait")];
                if let Some(l) = line {
                    let loc = match column {
                        Some(c) => format!("+{l}:{c}"),
                        None => format!("+{l}"),
                    };
                    args.push(OsString::from(loc));
                }
                args.push(OsString::from("--"));
                args.push(OsString::from(path));
                EditorInvocation {
                    display_name: "Emacs".into(),
                    program,
                    args,
                    uses_generic_opener: false,
                }
            }),
            "gvim" | "neovide" => env.find_in_path(first).map(|program| {
                let mut args = Vec::new();
                if let Some(l) = line {
                    args.push(OsString::from(format!("+{l}")));
                }
                args.push(OsString::from("--"));
                args.push(OsString::from(path));
                EditorInvocation {
                    display_name: base.clone(),
                    program,
                    args,
                    uses_generic_opener: false,
                }
            }),
            _ => None,
        };
        if inv.is_some() {
            return inv;
        }
    }
    None
}

fn resolve_system_default_editor(
    file: &ResolvedFile,
    env: &dyn EnvProbe,
    must_avoid_generic_opener: bool,
) -> Result<EditorInvocation, LinkOpenError> {
    let path_str = file.canonical.to_string_lossy().into_owned();

    #[cfg(target_os = "macos")]
    {
        if file.is_text_like {
            return Ok(EditorInvocation {
                display_name: "default text editor".into(),
                program: PathBuf::from("open"),
                args: vec![OsString::from("-t"), OsString::from(path_str)],
                uses_generic_opener: false,
            });
        }
        if must_avoid_generic_opener {
            return Err(LinkOpenError::ExecutableRequiresExplicitEditor(
                file.canonical.clone(),
            ));
        }
        return Ok(EditorInvocation {
            display_name: "default app".into(),
            program: PathBuf::from("open"),
            args: vec![OsString::from(path_str)],
            uses_generic_opener: true,
        });
    }

    #[cfg(target_os = "windows")]
    {
        if must_avoid_generic_opener {
            return Err(LinkOpenError::ExecutableRequiresExplicitEditor(
                file.canonical.clone(),
            ));
        }
        return Ok(EditorInvocation {
            display_name: "default app".into(),
            program: PathBuf::from("explorer"),
            args: vec![OsString::from(path_str)],
            uses_generic_opener: true,
        });
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        // On Linux, resolve the user's default `text/plain` `.desktop` editor first so
        // `.html`, `.svg`, and `.sh` open in a file editor instead of a browser or shell.
        if (file.is_text_like || must_avoid_generic_opener)
            && let Some(desktop_path) = env.query_default_text_desktop()
            && let Some(inv) = parse_desktop_entry(&desktop_path, &path_str, env)
        {
            return Ok(inv);
        }
        if must_avoid_generic_opener {
            return Err(LinkOpenError::ExecutableRequiresExplicitEditor(
                file.canonical.clone(),
            ));
        }
        let opener = env
            .find_in_path("xdg-open")
            .ok_or_else(|| LinkOpenError::EditorNotFound("xdg-open was not found on PATH.".into()))?;
        Ok(EditorInvocation {
            display_name: "default app".into(),
            program: opener,
            args: vec![OsString::from(path_str)],
            uses_generic_opener: true,
        })
    }
}

#[cfg(target_os = "linux")]
fn locate_desktop_file(name: &str) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(home) = std::env::var("XDG_DATA_HOME") {
        roots.push(PathBuf::from(home).join("applications"));
    } else if let Ok(home) = std::env::var("HOME") {
        roots.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    for dir in data_dirs.split(':').filter(|s| !s.is_empty()) {
        roots.push(PathBuf::from(dir).join("applications"));
    }
    for root in roots {
        let p = root.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Parses a minimal freedesktop `[Desktop Entry]` `Exec=`, `Name=`, and `Terminal=`.
#[cfg(any(target_os = "linux", test))]
fn parse_desktop_entry(desktop_path: &Path, file_path: &str, env: &dyn EnvProbe) -> Option<EditorInvocation> {
    let content = fs::read_to_string(desktop_path).ok()?;
    let mut in_main = false;
    let mut exec_line = None;
    let mut display_name = None;
    let mut terminal = false;
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        if let Some(v) = line.strip_prefix("Exec=") {
            exec_line = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("Name=") {
            if display_name.is_none() {
                display_name = Some(v.trim().to_string());
            }
        } else if let Some(v) = line.strip_prefix("Terminal=") {
            terminal = v.trim().eq_ignore_ascii_case("true");
        }
    }
    let exec = exec_line?;
    let tokens = split_desktop_exec(&exec);
    let (program_raw, rest) = tokens.split_first()?;
    let program = env.find_in_path(program_raw)?;
    let mut args = Vec::new();
    let mut placed_file = false;
    for tok in rest {
        match tok.as_str() {
            "%f" | "%F" | "%u" | "%U" => {
                args.push(OsString::from(file_path));
                placed_file = true;
            }
            t if t.starts_with('%') && t.len() == 2 => {}
            other => args.push(OsString::from(other)),
        }
    }
    if !placed_file {
        args.push(OsString::from(file_path));
    }
    let name = display_name.unwrap_or_else(|| program_raw.clone());
    if terminal {
        let term = find_terminal(env)?;
        let term_name = term
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut targs = Vec::new();
        if term_name == "gnome-terminal" {
            targs.push(OsString::from("--"));
        } else if term_name != "xdg-terminal-exec" {
            targs.push(OsString::from("-e"));
        }
        targs.push(program.into_os_string());
        targs.extend(args);
        return Some(EditorInvocation {
            display_name: name,
            program: term,
            args: targs,
            uses_generic_opener: false,
        });
    }
    Some(EditorInvocation {
        display_name: name,
        program,
        args,
        uses_generic_opener: false,
    })
}

#[cfg(any(target_os = "linux", test))]
fn split_desktop_exec(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) if c == '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None if c == '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            None => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Spawns `invocation` on a background thread and reports the outcome via `outcomes_tx`.
pub fn spawn_editor_async(
    element_id: String,
    invocation: EditorInvocation,
    outcomes_tx: Sender<LaunchOutcome>,
    waker: SharedWake,
) {
    thread::spawn(move || {
        let mut command = Command::new(&invocation.program);
        command
            .args(&invocation.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        crate::process::hide_console(&mut command);

        let result = match command.spawn() {
            Err(e) => Err(format!(
                "Could not launch {}: {e}",
                invocation.display_name
            )),
            Ok(mut child) => match child.wait_timeout(SPAWN_CHECK_TIMEOUT) {
                Ok(Some(status)) if status.success() => {
                    Ok(format!("Opened in {}", invocation.display_name))
                }
                Ok(Some(status)) => {
                    let mut stderr_buf = Vec::new();
                    if let Some(mut stderr) = child.stderr.take() {
                        let _ = stderr
                            .by_ref()
                            .take(MAX_STDERR_BYTES as u64)
                            .read_to_end(&mut stderr_buf);
                    }
                    let detail = String::from_utf8_lossy(&stderr_buf).trim().to_string();
                    let msg = if detail.is_empty() {
                        format!(
                            "{} exited with status {status}",
                            invocation.display_name
                        )
                    } else {
                        format!("{}: {detail}", invocation.display_name)
                    };
                    Err(msg)
                }
                Ok(None) => {
                    // Still running (GUI editor opened cleanly). Reap on exit to avoid zombies.
                    let _ = thread::Builder::new()
                        .name("crtalo-link-reap".into())
                        .spawn(move || {
                            let _ = child.wait();
                        });
                    Ok(format!("Opened in {}", invocation.display_name))
                }
                Err(e) => Err(format!(
                    "Failed waiting for {}: {e}",
                    invocation.display_name
                )),
            },
        };

        let _ = outcomes_tx.send(LaunchOutcome { element_id, result });
        wake(&waker);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeEnv {
        vars: HashMap<String, String>,
        bins: HashMap<String, PathBuf>,
        desktop: Option<PathBuf>,
    }

    impl FakeEnv {
        fn new() -> Self {
            Self {
                vars: HashMap::new(),
                bins: HashMap::new(),
                desktop: None,
            }
        }
    }

    impl EnvProbe for FakeEnv {
        fn var(&self, name: &str) -> Option<String> {
            self.vars.get(name).cloned()
        }
        fn find_in_path(&self, bin: &str) -> Option<PathBuf> {
            self.bins.get(bin).cloned()
        }
        fn query_default_text_desktop(&self) -> Option<PathBuf> {
            self.desktop.clone()
        }
    }

    #[test]
    fn resolves_relative_and_detects_symlink_escape() {
        let base = std::env::temp_dir().join(format!("crtalo-links-test-{}", uuid::Uuid::new_v4()));
        let proj = base.join("proj");
        let outside = base.join("outside.txt");
        fs::create_dir_all(proj.join(".crtalo/drawings")).unwrap();
        fs::write(&outside, "secret").unwrap();
        let inside = proj.join("notes.md");
        fs::write(&inside, "hello").unwrap();
        let drawing = proj.join(".crtalo/drawings/d.rune-canvas.json");
        fs::write(&drawing, "{}").unwrap();

        let res = resolve_file_path("notes.md", Some(&drawing), None).unwrap();
        assert!(res.within_project);
        assert!(res.is_text_like);

        #[cfg(unix)]
        {
            let link = proj.join("escape.txt");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            let esc = resolve_file_path("escape.txt", Some(&drawing), None).unwrap();
            assert!(!esc.within_project, "symlink escape must not be within_project");
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn auto_skips_tui_editor_and_uses_desktop_entry() {
        let base = std::env::temp_dir().join(format!("crtalo-links-ed-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        let file = base.join("script.sh");
        fs::write(&file, "#!/bin/sh\necho hi\n").unwrap();
        let desktop = base.join("my-editor.desktop");
        fs::write(
            &desktop,
            "[Desktop Entry]\nName=MyEditor\nExec=my-ed %F\nTerminal=false\n",
        )
        .unwrap();

        let resolved = ResolvedFile {
            canonical: file.clone(),
            within_project: true,
            is_executable: true,
            is_dangerous_ext: true,
            is_text_like: true,
        };

        let mut env = FakeEnv::new();
        env.vars.insert("EDITOR".into(), "nvim".into());
        env.bins.insert("nvim".into(), PathBuf::from("/usr/bin/nvim"));
        env.bins.insert("my-ed".into(), PathBuf::from("/usr/bin/my-ed"));
        env.desktop = Some(desktop);

        let inv = resolve_editor(
            &resolved,
            Some(12),
            Some(4),
            None,
            &LinkSettings::default(),
            &env,
        )
        .unwrap();
        assert_eq!(inv.display_name, "MyEditor");
        assert_eq!(inv.program, PathBuf::from("/usr/bin/my-ed"));
        assert!(!inv.uses_generic_opener);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn executable_refuses_generic_xdg_open_fallback() {
        let resolved = ResolvedFile {
            canonical: PathBuf::from("/tmp/danger.sh"),
            within_project: true,
            is_executable: true,
            is_dangerous_ext: true,
            is_text_like: true,
        };
        let mut env = FakeEnv::new();
        env.bins
            .insert("xdg-open".into(), PathBuf::from("/usr/bin/xdg-open"));

        let err = resolve_editor(
            &resolved,
            None,
            None,
            None,
            &LinkSettings::default(),
            &env,
        )
        .unwrap_err();
        assert!(matches!(err, LinkOpenError::ExecutableRequiresExplicitEditor(_)));
    }

    #[test]
    fn preset_editor_argv_supports_line_and_col() {
        let resolved = ResolvedFile {
            canonical: PathBuf::from("/repo/src/main.rs"),
            within_project: true,
            is_executable: false,
            is_dangerous_ext: false,
            is_text_like: true,
        };
        let mut env = FakeEnv::new();
        env.bins.insert("code".into(), PathBuf::from("/usr/bin/code"));
        let settings = LinkSettings {
            editor_mode: EditorMode::VsCode,
            ..LinkSettings::default()
        };
        let inv = resolve_editor(&resolved, Some(42), Some(7), None, &settings, &env).unwrap();
        assert_eq!(
            inv.args,
            vec![
                OsString::from("--goto"),
                OsString::from("/repo/src/main.rs:42:7")
            ]
        );
    }
}
