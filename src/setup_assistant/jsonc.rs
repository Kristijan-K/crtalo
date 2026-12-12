//! Read-only JSONC parsing for the setup assistant: comments and trailing commas are
//! accepted for inspection, and the original configuration text is never modified.
//! Moved mechanically from setup_assistant.rs; parse_jsonc and ParsedJsonc are
//! re-exported by the parent module so crate::setup_assistant::parse_jsonc is unchanged.

use serde_json::Value;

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
