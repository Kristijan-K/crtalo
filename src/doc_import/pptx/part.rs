//! Bounded part lookup over an abstract OPC package.
//!
//! The shared OPC reader (F06) owns ZIP handling. This module only needs a `PartSource`
//! that returns the bytes of a normalized package part name. Every read is counted
//! against per-part and per-job budgets before any XML parsing happens.

use std::collections::HashMap;

use super::error::{Diag, PptxError};

/// Largest single XML part accepted (spec §4.2: 32 MiB).
pub const MAX_PART_BYTES: usize = 32 * 1024 * 1024;
/// Total inflated bytes accepted per deck (spec §4.2: 256 MiB).
pub const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
/// Maximum number of distinct parts a single deck read may load.
pub const MAX_PARTS: usize = 20_000;

/// Source of package part bytes. `name` is already normalized: no leading slash,
/// no `.` or `..` segments, forward slashes only.
pub trait PartSource {
    /// Returns `Ok(None)` when the part does not exist.
    fn read_part(&self, name: &str) -> Result<Option<Vec<u8>>, PptxError>;
}

/// Normalizes a package part name. Rejects backslashes, NUL, drive or scheme
/// prefixes, and any `..` that would climb above the package root.
pub fn normalize(name: &str) -> Result<String, PptxError> {
    if name.contains('\\') || name.contains('\0') || name.contains(':') {
        return Err(PptxError::new("unsafe_part_name", name));
    }
    let mut out: Vec<&str> = Vec::new();
    for seg in name.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.pop().is_none() {
                    return Err(PptxError::new("part_escapes_root", name));
                }
            }
            s => out.push(s),
        }
    }
    if out.is_empty() {
        return Err(PptxError::new("unsafe_part_name", name));
    }
    Ok(out.join("/"))
}

/// Resolves a relationship target relative to the directory of `source_part`.
/// Absolute targets (leading `/`) resolve from the package root. External targets
/// (anything with a scheme, such as `http:`) are never resolved and return `None`.
pub fn resolve_target(source_part: &str, target: &str) -> Result<Option<String>, PptxError> {
    if target.contains(':') {
        return Ok(None);
    }
    let joined = if let Some(abs) = target.strip_prefix('/') {
        abs.to_string()
    } else {
        let dir = match source_part.rfind('/') {
            Some(i) => &source_part[..i],
            None => "",
        };
        if dir.is_empty() {
            target.to_string()
        } else {
            format!("{dir}/{target}")
        }
    };
    normalize(&joined).map(Some)
}

/// Caches parts read during one deck open. Enforces count and byte budgets before
/// the bytes are parsed, and never re-reads a part it already holds.
pub struct PartCache<'s, S: PartSource> {
    source: &'s S,
    parts: HashMap<String, String>,
    total_bytes: usize,
    diags: Vec<Diag>,
}

impl<'s, S: PartSource> PartCache<'s, S> {
    pub fn new(source: &'s S) -> Self {
        Self { source, parts: HashMap::new(), total_bytes: 0, diags: Vec::new() }
    }

    /// Loads `name` (already normalized) if not yet cached. Returns whether it exists.
    /// Non-UTF-8 content is a malformed-part error, not a lossy decode.
    pub fn load(&mut self, name: &str) -> Result<bool, PptxError> {
        if self.parts.contains_key(name) {
            return Ok(true);
        }
        if self.parts.len() >= MAX_PARTS {
            return Err(PptxError::new("budget_exceeded", "part count"));
        }
        let Some(bytes) = self.source.read_part(name)? else {
            return Ok(false);
        };
        if bytes.len() > MAX_PART_BYTES {
            return Err(PptxError::new("budget_exceeded", format!("part {name} is {} bytes", bytes.len())));
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        if self.total_bytes > MAX_TOTAL_BYTES {
            return Err(PptxError::new("budget_exceeded", "deck inflated size"));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| PptxError::new("malformed_part", format!("{name} is not UTF-8")))?;
        self.parts.insert(name.to_string(), text);
        Ok(true)
    }

    /// Text of a part previously loaded with `load`.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.parts.get(name).map(String::as_str)
    }

    /// Loads a part that must exist and returns its text.
    pub fn require(&mut self, name: &str) -> Result<&str, PptxError> {
        if !self.load(name)? {
            return Err(PptxError::new("part_missing", name));
        }
        Ok(self.text(name).unwrap_or_default())
    }

    pub fn warn(&mut self, code: &'static str, detail: impl Into<String>) {
        self.diags.push(Diag::warn(code, detail));
    }

    pub fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
}
