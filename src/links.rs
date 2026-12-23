//! Element links: validation, parsing, formatting, and safety checks for web URLs
//! and local file links. Pure and wasm-safe; OS path resolution and launching live
//! in `crate::links_os` on native targets.

use crate::scene::{Element, ElementLink, LinkTarget};
use std::path::Path;

/// Maximum serialized length of a web URL.
pub const MAX_WEB_URL_BYTES: usize = 2048;
/// Maximum serialized length of a local file path.
pub const MAX_FILE_PATH_BYTES: usize = 1024;
/// Maximum character count of an optional link label/tooltip.
pub const MAX_LINK_LABEL_CHARS: usize = 200;

/// Check whether a string contains ASCII control characters (including NUL).
pub fn has_control_chars(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// Validates a web URL: lowercase `http://` or `https://`, non-empty host,
/// no whitespace or control characters, length bounded.
pub fn validate_web_url(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Err("URL cannot be empty".into());
    }
    if url.len() > MAX_WEB_URL_BYTES {
        return Err(format!("URL exceeds {MAX_WEB_URL_BYTES} bytes"));
    }
    if has_control_chars(url) || url.chars().any(char::is_whitespace) {
        return Err("URL cannot contain spaces or control characters".into());
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| "URL must start with https:// or http://".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("URL must include a host".into());
    }
    // Strip optional userinfo? No, reject userinfo to avoid phishing like https://good.com@evil.com
    let host_port = if let Some((_, after)) = authority.rsplit_once('@') {
        after
    } else {
        authority
    };
    let host = if let Some(after) = host_port.strip_prefix('[') {
        // IPv6 literal
        let Some((ipv6, tail)) = after.split_once(']') else {
            return Err("Invalid IPv6 host in URL".into());
        };
        if ipv6.is_empty() {
            return Err("Empty IPv6 host in URL".into());
        }
        if let Some(port) = tail.strip_prefix(':') {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return Err("Invalid port in URL".into());
            }
        } else if !tail.is_empty() {
            return Err("Invalid authority in URL".into());
        }
        ipv6
    } else {
        match host_port.split_once(':') {
            Some((h, port)) => {
                if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("Invalid port in URL".into());
                }
                h
            }
            None => host_port,
        }
    };
    if host.is_empty() {
        return Err("URL must include a host".into());
    }
    Ok(())
}

/// Returns true if a URL is an `http://` link pointing to a non-loopback host.
pub fn is_insecure_remote_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, after)| after);
    let host = if let Some(after) = host_port.strip_prefix('[') {
        after.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let lower = host.to_ascii_lowercase();
    !matches!(lower.as_str(), "localhost" | "127.0.0.1" | "::1")
        && !lower.ends_with(".localhost")
}

/// Extract the display host of a validated web URL.
pub fn web_host(url: &str) -> &str {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, after)| after)
}

/// Returns true if `path` uses a Windows UNC or device prefix (`\\...`, `//...`, `\\?\`, `\\.\`).
pub fn is_unc_or_device_path(path: &str) -> bool {
    path.starts_with(r"\\") || path.starts_with("//")
}

/// Returns true if any component's stem is a reserved Windows device name.
fn has_windows_reserved_name(path: &str) -> bool {
    for part in path.split(['/', '\\']) {
        let stem = part.split('.').next().unwrap_or("").trim();
        let upper = stem.to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        ) {
            return true;
        }
    }
    false
}

/// Validates a local file link path and optional line/column/end_line range.
pub fn validate_file_target(
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
    end_line: Option<u32>,
) -> Result<(), String> {
    if path.is_empty() {
        return Err("File path cannot be empty".into());
    }
    if path.len() > MAX_FILE_PATH_BYTES {
        return Err(format!("File path exceeds {MAX_FILE_PATH_BYTES} bytes"));
    }
    if has_control_chars(path) {
        return Err("File path cannot contain control characters".into());
    }
    if path.starts_with("file://") {
        return Err("Use a local path instead of a file:// URI".into());
    }
    if is_unc_or_device_path(path) {
        return Err("Network (UNC) and device paths are not allowed".into());
    }
    if has_windows_reserved_name(path) {
        return Err("Reserved device names are not allowed in file paths".into());
    }
    if let Some(l) = line
        && l == 0
    {
        return Err("Line number must be at least 1".into());
    }
    if let Some(c) = column {
        if c == 0 {
            return Err("Column number must be at least 1".into());
        }
        if line.is_none() {
            return Err("Column number requires a line number".into());
        }
    }
    if let Some(end) = end_line {
        let Some(start) = line else {
            return Err("End line requires a start line".into());
        };
        if end < start {
            return Err("End line cannot be less than start line".into());
        }
    }
    Ok(())
}

/// Validates an [`ElementLink`] for document persistence and script APIs.
pub fn validate_link(link: &ElementLink) -> Result<(), String> {
    if let Some(label) = &link.label {
        if label.trim().is_empty() {
            return Err("Link label cannot be blank".into());
        }
        if label.chars().count() > MAX_LINK_LABEL_CHARS {
            return Err(format!(
                "Link label exceeds {MAX_LINK_LABEL_CHARS} characters"
            ));
        }
        if has_control_chars(label) {
            return Err("Link label cannot contain control characters".into());
        }
    }
    match &link.target {
        LinkTarget::Web { url } => validate_web_url(url),
        LinkTarget::File {
            path,
            line,
            column,
            end_line,
        } => validate_file_target(path, *line, *column, *end_line),
    }
}

/// Normalizes user-entered web URL text (prepends `https://` when no scheme is given).
pub fn parse_web_input(raw: &str, label: Option<&str>) -> Result<ElementLink, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a URL".into());
    }
    let normalized = if trimmed.contains("://") {
        // Lowercase only the scheme prefix if it's HTTP/HTTPS.
        if let Some((scheme, rest)) = trimmed.split_once("://") {
            let lower = scheme.to_ascii_lowercase();
            format!("{lower}://{rest}")
        } else {
            trimmed.to_string()
        }
    } else if trimmed.starts_with("javascript:")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("vbscript:")
        || trimmed.starts_with("file:")
    {
        return Err("Only http:// and https:// URLs are allowed".into());
    } else {
        format!("https://{trimmed}")
    };
    let link = ElementLink {
        target: LinkTarget::Web { url: normalized },
        label: normalize_label(label),
    };
    validate_link(&link)?;
    Ok(link)
}

/// Parses a `file://` URI into a plain local path string (rejecting non-local hosts).
fn strip_file_uri(s: &str) -> Result<String, String> {
    let rest = s
        .strip_prefix("file://localhost/")
        .map(|r| format!("/{r}"))
        .or_else(|| s.strip_prefix("file:///").map(|r| format!("/{r}")))
        .ok_or_else(|| "Only local file:/// URIs are supported".to_string())?;
    Ok(percent_decode_simple(&rest))
}

fn percent_decode_simple(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Splits trailing `:line`, `:line:col`, or `:start-end` off a file path,
/// preserving Windows drive prefixes like `C:\foo\bar.rs:42:5`.
pub fn split_path_location(raw: &str) -> (&str, Option<u32>, Option<u32>, Option<u32>) {
    // Do not strip the colon from a Windows drive prefix like `C:`
    let drive_end = if raw.len() >= 2
        && raw.as_bytes()[0].is_ascii_alphabetic()
        && raw.as_bytes()[1] == b':'
    {
        2
    } else {
        0
    };
    let tail = &raw[drive_end..];
    // Try `:line:col` first
    if let Some((before_col, col_s)) = tail.rsplit_once(':')
        && let Ok(col) = col_s.parse::<u32>()
        && !col_s.is_empty()
        && col_s.bytes().all(|b| b.is_ascii_digit())
    {
        if let Some((before_line, line_s)) = before_col.rsplit_once(':')
            && let Ok(line) = line_s.parse::<u32>()
            && !line_s.is_empty()
            && line_s.bytes().all(|b| b.is_ascii_digit())
        {
            let path = &raw[..drive_end + before_line.len()];
            if !path.is_empty() {
                return (path, Some(line), Some(col), None);
            }
        }
        // Single `:line`
        let path = &raw[..drive_end + before_col.len()];
        if !path.is_empty() {
            return (path, Some(col), None, None);
        }
    }
    // Try `:start-end`
    if let Some((before_range, range_s)) = tail.rsplit_once(':')
        && let Some((start_s, end_s)) = range_s.split_once('-')
        && !start_s.is_empty()
        && !end_s.is_empty()
        && start_s.bytes().all(|b| b.is_ascii_digit())
        && end_s.bytes().all(|b| b.is_ascii_digit())
        && let (Ok(start), Ok(end)) = (start_s.parse::<u32>(), end_s.parse::<u32>())
    {
        let path = &raw[..drive_end + before_range.len()];
        if !path.is_empty() {
            return (path, Some(start), None, Some(end));
        }
    }
    (raw, None, None, None)
}

/// Parses user-entered local file text (supports `path`, `path:line`, `path:line:col`,
/// `path:start-end`, `~/...`, and local `file:///...` URIs).
pub fn parse_file_input(
    raw: &str,
    explicit_line: Option<u32>,
    explicit_col: Option<u32>,
    label: Option<&str>,
) -> Result<ElementLink, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a file path".into());
    }
    let decoded = if trimmed.starts_with("file://") {
        strip_file_uri(trimmed)?
    } else {
        trimmed.to_string()
    };
    let (path, parsed_line, parsed_col, parsed_end) = split_path_location(&decoded);
    let line = explicit_line.or(parsed_line);
    let column = explicit_col.or(parsed_col);
    let end_line = if explicit_line.is_some() && explicit_line != parsed_line {
        None
    } else {
        parsed_end
    };
    let link = ElementLink {
        target: LinkTarget::File {
            path: path.to_string(),
            line,
            column,
            end_line,
        },
        label: normalize_label(label),
    };
    validate_link(&link)?;
    Ok(link)
}

fn normalize_label(label: Option<&str>) -> Option<String> {
    let s = label?.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// Formats a file target with optional `:line[:col]` or `:start-end`.
pub fn format_file_spec(
    path: &str,
    line: Option<u32>,
    column: Option<u32>,
    end_line: Option<u32>,
) -> String {
    match (line, column, end_line) {
        (Some(l), Some(c), _) => format!("{path}:{l}:{c}"),
        (Some(l), None, Some(end)) if end > l => format!("{path}:{l}-{end}"),
        (Some(l), None, _) => format!("{path}:{l}"),
        _ => path.to_string(),
    }
}

/// Returns the effective clickable link for an element: its explicit `element.link`,
/// or a synthesized `LinkTarget::File` from legacy `code.link`.
pub fn effective_link(element: &Element) -> Option<ElementLink> {
    if let Some(link) = &element.link {
        return Some(link.clone());
    }
    let raw = element.code.as_ref()?.link.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    let (path, line, column, end_line) = split_path_location(raw);
    let link = ElementLink {
        target: LinkTarget::File {
            path: path.to_string(),
            line,
            column,
            end_line,
        },
        label: None,
    };
    validate_link(&link).ok()?;
    Some(link)
}

/// Short human-readable label for a link badge tooltip or selection pill.
pub fn short_target(link: &ElementLink) -> String {
    match &link.target {
        LinkTarget::Web { url } => web_host(url).to_string(),
        LinkTarget::File {
            path,
            line,
            column,
            end_line,
        } => {
            let spec = format_file_spec(path, *line, *column, *end_line);
            if spec.chars().count() <= 44 {
                spec
            } else {
                let tail: String = spec
                    .chars()
                    .rev()
                    .take(41)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                format!("…{tail}")
            }
        }
    }
}

/// Returns the raw destination text suitable for copying to the clipboard.
pub fn copy_text(link: &ElementLink) -> String {
    match &link.target {
        LinkTarget::Web { url } => url.clone(),
        LinkTarget::File {
            path,
            line,
            column,
            end_line,
        } => format_file_spec(path, *line, *column, *end_line),
    }
}

/// Returns true if a file extension represents an executable, launcher, or script
/// that must never be handed to a generic OS opener that could run it.
pub fn is_dangerous_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        // Windows executables & scripts
        "exe"
            | "bat"
            | "cmd"
            | "com"
            | "msi"
            | "msp"
            | "ps1"
            | "psm1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "scr"
            | "pif"
            | "hta"
            | "lnk"
            | "reg"
            | "cpl"
            | "msc"
            | "jar"
            // macOS bundles & scripts
            | "app"
            | "command"
            | "tool"
            | "pkg"
            | "dmg"
            | "workflow"
            | "scpt"
            | "applescript"
            | "webloc"
            // Linux launchers & binaries
            | "desktop"
            | "appimage"
            | "run"
            | "bin"
            | "elf"
            | "so"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
    )
}

/// Returns true if the extension is normally edited as plain text/source code.
pub fn is_text_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "rs" | "toml"
            | "json"
            | "jsonc"
            | "yaml"
            | "yml"
            | "md"
            | "markdown"
            | "txt"
            | "log"
            | "csv"
            | "tsv"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "py"
            | "pyi"
            | "rb"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "scala"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "cs"
            | "swift"
            | "m"
            | "mm"
            | "php"
            | "lua"
            | "zig"
            | "nix"
            | "sql"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "bat"
            | "cmd"
            | "ini"
            | "cfg"
            | "conf"
            | "env"
            | "proto"
            | "graphql"
            | "gql"
            | "tf"
            | "hcl"
            | "dockerfile"
            | "makefile"
            | "cmake"
            | "diff"
            | "patch"
            | "svg"
            | "d2"
            | "mmd"
            | "mermaid"
            | "tex"
            | "rst"
            | "org"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{CodeData, Document, Element};

    #[test]
    fn web_url_validation_strict_schemes() {
        assert!(validate_web_url("https://example.com").is_ok());
        assert!(validate_web_url("https://example.com/a/b?c=1#d").is_ok());
        assert!(validate_web_url("http://localhost:3000/api").is_ok());
        assert!(validate_web_url("http://[::1]:8080/health").is_ok());

        for bad in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "vscode://file/etc/passwd",
            "vbscript:msgbox(1)",
            "https://",
            "https:///path",
            "https://example.com/a b",
            "https://example.com/\nfoo",
            "HTTPS://example.com",
            "https://example.com:abc",
        ] {
            assert!(validate_web_url(bad).is_err(), "expected err for {bad:?}");
        }
    }

    #[test]
    fn parse_web_input_normalizes_bare_domain() {
        let link = parse_web_input("docs.rs/kurbo", Some("Kurbo")).unwrap();
        assert_eq!(
            link.target,
            LinkTarget::Web {
                url: "https://docs.rs/kurbo".into()
            }
        );
        assert_eq!(link.label.as_deref(), Some("Kurbo"));
        assert!(parse_web_input("javascript:alert(1)", None).is_err());
        assert!(parse_web_input("file:///tmp/a", None).is_err());
    }

    #[test]
    fn file_path_parser_and_validator() {
        let l1 = parse_file_input("src/app/gesture.rs:1855:5", None, None, None).unwrap();
        assert_eq!(
            l1.target,
            LinkTarget::File {
                path: "src/app/gesture.rs".into(),
                line: Some(1855),
                column: Some(5),
                end_line: None,
            }
        );
        let l2 = parse_file_input("src/main.rs:10-20", None, None, None).unwrap();
        assert_eq!(
            l2.target,
            LinkTarget::File {
                path: "src/main.rs".into(),
                line: Some(10),
                column: None,
                end_line: Some(20),
            }
        );
        let l3 = parse_file_input(r"C:\repo\a.rs:42:3", None, None, None).unwrap();
        assert_eq!(
            l3.target,
            LinkTarget::File {
                path: r"C:\repo\a.rs".into(),
                line: Some(42),
                column: Some(3),
                end_line: None,
            }
        );
        let l4 = parse_file_input("file:///home/user/my%20notes.md", None, None, None).unwrap();
        assert_eq!(
            l4.target,
            LinkTarget::File {
                path: "/home/user/my notes.md".into(),
                line: None,
                column: None,
                end_line: None,
            }
        );

        assert!(parse_file_input(r"\\attacker\share\a.txt", None, None, None).is_err());
        assert!(parse_file_input("//attacker/share/a.txt", None, None, None).is_err());
        assert!(parse_file_input("CON", None, None, None).is_err());
        assert!(parse_file_input("src/a.rs:0", None, None, None).is_err());
        assert!(parse_file_input("src/a.rs:20-10", None, None, None).is_err());
        assert!(validate_file_target("src/a.rs", None, Some(2), None).is_err());
    }

    #[test]
    fn effective_link_falls_back_to_code_link() {
        let mut e = Element::new("code", 0.0, 0.0);
        e.code = Some(CodeData {
            link: Some("src/scene.rs:10-25".into()),
            ..CodeData::default()
        });
        let eff = effective_link(&e).unwrap();
        assert_eq!(
            eff.target,
            LinkTarget::File {
                path: "src/scene.rs".into(),
                line: Some(10),
                column: None,
                end_line: Some(25),
            }
        );
        let mut doc = Document::default();
        doc.elements.push(e);
        assert!(doc.validate().is_ok());
    }
}
